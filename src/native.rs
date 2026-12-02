//! Device/vision worker. JSON headers followed by exact-length image/tensor buffers.
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
mod ocr;
mod ctc;
mod vision;
mod preprocess;
mod scheduler;
pub(crate) mod config_file;
#[cfg(windows)]
mod wgc;
#[cfg(windows)]
mod gdi;
#[cfg(windows)]
mod shared_frame;

#[cfg(windows)]
fn protocol_output() -> Result<Box<dyn Write>,String> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{Foundation::*,System::{Threading::GetCurrentProcess,Console::*}};
    unsafe {
        let mut handle=std::ptr::null_mut();
        if DuplicateHandle(GetCurrentProcess(),GetStdHandle(STD_OUTPUT_HANDLE),GetCurrentProcess(),
            &mut handle,0,0,DUPLICATE_SAME_ACCESS)==0 {return Err(std::io::Error::last_os_error().to_string());}
        // SDKs print diagnostics from C. Keep those off the binary protocol pipe.
        SetStdHandle(STD_OUTPUT_HANDLE,GetStdHandle(STD_ERROR_HANDLE));
        for crt in ["msvcrt.dll","ucrtbase.dll"] {
            if let Ok(lib)=libloading::Library::new(crt) {
                if let Ok(dup)=lib.get::<unsafe extern "C" fn(i32,i32)->i32>(b"_dup2\0") {dup(2,1);}
            }
        }
        Ok(Box::new(std::fs::File::from_raw_handle(handle)))
    }
}
#[cfg(not(windows))]
fn protocol_output()->Result<Box<dyn Write>,String> {Ok(Box::new(std::io::stdout()))}

fn number(v: &Value, key: &str) -> Result<usize, String> {
    v[key].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| format!("invalid {key}"))
}
fn image_len(w: usize, h: usize) -> Result<usize, String> {
    w.checked_mul(h).and_then(|n| n.checked_mul(3)).filter(|n| *n > 0 && *n <= 64*1024*1024)
        .ok_or_else(|| "invalid image dimensions".into())
}

pub fn serve() -> Result<(), String> {
    let mut input = std::io::stdin().lock();
    let mut output = protocol_output()?;
    let mut line = String::new();
    let mut ocr = ocr::OcrEngine::default();
    let mut matcher = vision::Matcher::default();
    loop {
        line.clear();
        if input.read_line(&mut line).map_err(|e| e.to_string())? == 0 { return Ok(()); }
        let request: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        let len = number(&request, "bytes")?;
        if len > 64*1024*1024 { return Err("request too large".into()); }
        let mut data = vec![0; len];
        input.read_exact(&mut data).map_err(|e| e.to_string())?;
        let (mut reply, bytes) = match execute(&request, &data, &mut ocr, &mut matcher) {
            Ok((reply, bytes)) => (reply, bytes),
            Err(error) => (json!({"ok":false,"error":error}), Vec::new()),
        };
        reply["bytes"] = json!(bytes.len());
        writeln!(output, "{reply}").and_then(|_| output.write_all(&bytes))
            .and_then(|_| output.flush()).map_err(|e| e.to_string())?;
    }
}

fn execute(r: &Value, data: &[u8], ocr: &mut ocr::OcrEngine, matcher: &mut vision::Matcher) -> Result<(Value, Vec<u8>), String> {
    match r["command"].as_str().unwrap_or("") {
        "ping" => Ok((json!({"ok":true,"protocol":1,"features":["schedule","task_worker","sougenbi","goryou_realm","moon_sea","orochi","dungeons","farming","exploration","realm_raid","scrolls","guild","activities","config_file","shared_frame","desktop_input"]}), vec![])),
        "config_read" | "config_write" => config_file::execute(r, data),
        "schedule" => Ok((scheduler::schedule(serde_json::from_value(r.clone()).map_err(|err| err.to_string())?), vec![])),
        "ctc_decode" => Ok((json!({"ok":true,"results":ctc::decode(r,data)?}),vec![])),
        "ocr_filter_boxes" => {
            let boxes=preprocess::filter_boxes(data,number(r,"width")?,number(r,"height")?)?;
            Ok((json!({"ok":true,"count":boxes.len()/8}),boxes.iter().flat_map(|v|v.to_le_bytes()).collect()))
        }
        "ocr_normalize" => {
            let (w,h,pw)=(number(r,"width")?,number(r,"height")?,number(r,"padded_width")?);
            let frame=vision::Frame::new(data,w,h,3)?;
            let values=preprocess::normalize(frame,pw,r["kind"].as_str().unwrap_or(""))?;
            Ok((json!({"ok":true,"shape":[3,h,pw]}),values.iter().flat_map(|v|v.to_le_bytes()).collect()))
        }
        "ocr_image_infer" => {
            let model=r["model"].as_str().ok_or("missing OCR model path")?;
            let kind=r["kind"].as_str().ok_or("missing OCR normalization kind")?;
            let widths=r["widths"].as_array().filter(|v|!v.is_empty()).ok_or("missing OCR image widths")?;
            let (h,pw)=(number(r,"height")?,number(r,"padded_width")?);
            let count=widths.len().checked_mul(3).and_then(|n|n.checked_mul(h)).and_then(|n|n.checked_mul(pw))
                .filter(|n|*n>0 && *n<=16_777_216).ok_or("invalid OCR image batch size")?;
            let mut tensor=Vec::with_capacity(count);
            let mut offset=0_usize;
            for width in widths {
                let w=width.as_u64().and_then(|v|usize::try_from(v).ok()).ok_or("invalid OCR image width")?;
                let end=image_len(w,h)?.checked_add(offset).filter(|end|*end<=data.len()).ok_or("OCR image batch payload mismatch")?;
                tensor.extend(preprocess::normalize(vision::Frame::new(&data[offset..end],w,h,3)?,pw,kind)?);
                offset=end;
            }
            if offset!=data.len() {return Err("OCR image batch payload mismatch".into());}
            let (shape,bytes)=ocr.infer_values(model,vec![widths.len(),3,h,pw],&tensor)?;
            Ok((json!({"ok":true,"shape":shape}),bytes))
        }
        "match_map" => {
            let (w,h,tw,th,c)=(number(r,"width")?,number(r,"height")?,number(r,"template_width")?,number(r,"template_height")?,number(r,"channels")?);
            let n=w.checked_mul(h).and_then(|n|n.checked_mul(c)).ok_or("invalid source dimensions")?;
            let tn=tw.checked_mul(th).and_then(|n|n.checked_mul(c)).ok_or("invalid template dimensions")?;
            let masked=r["masked"].as_bool().unwrap_or(false);
            let mask_len=if masked {tw.checked_mul(th).ok_or("invalid mask dimensions")?} else {0};
            if n.checked_add(tn).and_then(|v|v.checked_add(mask_len))!=Some(data.len()) {return Err("match map payload size mismatch".into());}
            let source=vision::Frame::new(&data[..n],w,h,c)?;
            let template=vision::Frame::new(&data[n..n+tn],tw,th,c)?;
            let scores=matcher.map(source,template,if masked {Some(&data[n+tn..])} else {None})?;
            Ok((json!({"ok":true,"width":w-tw+1,"height":h-th+1}),scores.iter().flat_map(|s|s.to_le_bytes()).collect()))
        }
        "desktop_press" => {
            desktop_press(number(r,"hwnd")?,number(r,"x")?,number(r,"y")?,r["seconds"].as_f64().ok_or("missing press duration")?)?;
            Ok((json!({"ok":true}),vec![]))
        }
        #[cfg(windows)]
        "desktop_input" => {
            desktop_input(r)?;
            Ok((json!({"ok":true}),vec![]))
        }
        "ocr_infer" => {
            let model = r["model"].as_str().ok_or("missing OCR model path")?;
            let shape = r["shape"].as_array().ok_or("missing OCR tensor shape")?.iter()
                .map(|v|v.as_u64().and_then(|v|usize::try_from(v).ok()).ok_or("invalid OCR tensor dimension"))
                .collect::<Result<Vec<_>,_>>()?;
            let (shape,bytes)=ocr.infer(model,shape,data)?;
            Ok((json!({"ok":true,"shape":shape}),bytes))
        }
        "match" => {
            let (w,h,tw,th) = (number(r,"width")?,number(r,"height")?,number(r,"template_width")?,number(r,"template_height")?);
            let n = image_len(w,h)?;
            if data.len() != n + image_len(tw,th)? { return Err("image payload size mismatch".into()); }
            let (score,x,y) = match_rgb(&data[..n],w,h,&data[n..],tw,th)?;
            Ok((json!({"ok":true,"score":score,"x":x,"y":y}), vec![]))
        }
        "capture" => {
            let (w,h) = (number(r,"width")?,number(r,"height")?);
            let len = image_len(w,h)?;
            let hwnd = number(r,"hwnd")?;
            #[cfg(windows)]
            check_window_owner(hwnd, r["pid"].as_u64())?;
            let client = r["client"].as_bool().unwrap_or(false);
            let backend = r["backend"].as_str().unwrap_or("auto");
            if !matches!(backend, "auto" | "gdi" | "wgc") {
                return Err("invalid capture backend".into());
            }
            #[cfg(windows)]
            if client && backend != "gdi" {
                match wgc::capture(hwnd, (w, h)) {
                    Ok(Some(bytes)) => {
                        check_window_owner(hwnd, r["pid"].as_u64())?;
                        if let Some(name) = r["shared_frame"].as_str() {
                            shared_frame::write(name, len, |out| { out.copy_from_slice(&bytes); Ok(()) })?;
                            return Ok((json!({"ok":true,"width":w,"height":h,"backend":"wgc","shared_bytes":len}), vec![]));
                        }
                        return Ok((json!({"ok":true,"width":w,"height":h,"backend":"wgc"}), bytes));
                    }
                    Ok(None) if backend == "wgc" => return Err("no new WGC frame".into()),
                    Err(error) if backend == "wgc" => return Err(error),
                    _ => {}
                }
            }
            if backend == "wgc" {
                return Err("WGC client capture unavailable".into());
            }
            #[cfg(windows)]
            if let Some(name) = r["shared_frame"].as_str() {
                shared_frame::write(name, len, |out| gdi::capture(hwnd, (w,h), (w,h), client, out))?;
                check_window_owner(hwnd, r["pid"].as_u64())?;
                return Ok((json!({"ok":true,"width":w,"height":h,"backend":"gdi","shared_bytes":len}), vec![]));
            }
            let bytes = capture(hwnd,w,h,client)?;
            #[cfg(windows)]
            check_window_owner(hwnd, r["pid"].as_u64())?;
            Ok((json!({"ok":true,"width":w,"height":h,"backend":"gdi"}), bytes))
        }
        _ => Err("unsupported native command".into()),
    }
}

#[cfg(windows)]
fn desktop_press(hwnd:usize,x:usize,y:usize,seconds:f64)->Result<(),String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    if !seconds.is_finite() || !(0.0..=60.0).contains(&seconds) || x>65535 || y>65535 {
        return Err("invalid desktop press".into());
    }
    unsafe {
        let hwnd=hwnd as _;
        if IsWindow(hwnd)==0 {return Err("invalid window handle".into());}
        let point=((y<<16)|x) as isize;
        if PostMessageW(hwnd,WM_LBUTTONDOWN,1,point)==0 {return Err(std::io::Error::last_os_error().to_string());}
        std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
        if PostMessageW(hwnd,WM_LBUTTONUP,0,point)==0 {return Err(std::io::Error::last_os_error().to_string());}
        // Queue the release notification behind the posted button-up message.
        PostMessageW(hwnd,WM_CAPTURECHANGED,0,0);
        PostMessageW(hwnd,WM_MOUSEMOVE,0,point);
        Ok(())
    }
}
#[cfg(not(windows))]
fn desktop_press(_:usize,_:usize,_:usize,_:f64)->Result<(),String> {Err("Windows control unavailable".into())}

#[cfg(windows)]
fn check_window_owner(hwnd: usize, expected: Option<u64>) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(hwnd as _, &mut pid) } == 0 {
        return Err("invalid window handle".into());
    }
    if expected.is_some_and(|expected| expected != u64::from(pid)) {
        return Err("window owner changed".into());
    }
    Ok(())
}

#[cfg(windows)]
fn desktop_input(r: &Value) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use std::{thread::sleep, time::Duration};
    let handle = number(r, "hwnd")?;
    let hwnd = handle as _;
    let pid = r["pid"].as_u64();
    check_window_owner(handle, pid)?;
    let (w,h) = (number(r,"width")?,number(r,"height")?);
    let (vw,vh) = (number(r,"virtual_width")?,number(r,"virtual_height")?);
    if [w,h,vw,vh].contains(&0) || unsafe { IsWindow(hwnd) } == 0 {
        return Err("invalid input window or dimensions".into());
    }
    let point = |v: &Value| -> Result<isize, String> {
        let x = (v[0].as_f64().ok_or("invalid input point")? * vw as f64 / w as f64).round_ties_even();
        let y = (v[1].as_f64().ok_or("invalid input point")? * vh as f64 / h as f64).round_ties_even();
        if !(-32768.0..=32767.0).contains(&x) || !(-32768.0..=32767.0).contains(&y) {
            return Err("input point out of range".into());
        }
        Ok(((y as i16 as u16 as u32) << 16 | x as i16 as u16 as u32) as isize)
    };
    let post = |msg, flag, coord| {
        check_window_owner(handle, pid)?;
        if unsafe { PostMessageW(hwnd, msg, flag, coord) } != 0 { Ok(()) }
        else { Err(std::io::Error::last_os_error().to_string()) }
    };
    let moves = r["moves"].as_array().ok_or("missing input moves")?;
    let moves = moves.iter().map(point).collect::<Result<Vec<_>,_>>()?;
    let operation = r["operation"].as_str().unwrap_or("move");
    let mut drag = Vec::new();
    let mut end = 0;
    let mut hold = 0.0;
    if matches!(operation, "press" | "drag") {
        end = point(&r["end"])?;
        hold = r["hold"].as_f64().ok_or("missing input hold duration")?;
        if !(0.0..=60.0).contains(&hold) { return Err("invalid input hold duration".into()); }
        if operation == "drag" {
            for step in r["drag"].as_array().ok_or("missing drag steps")? {
                let delay = step["delay"].as_f64().filter(|d| (0.0..=1.0).contains(d)).ok_or("invalid drag delay")?;
                drag.push((point(&step["point"])?, delay));
            }
        }
    } else if operation != "move" { return Err("invalid input operation".into()); }
    for &coord in &moves { post(WM_MOUSEMOVE,0,coord)?; }
    if operation == "move" { return Ok(()); }
    let start = moves.last().copied().ok_or("missing input start")?;
    post(WM_LBUTTONDOWN,1,start)?;
    let result = (|| {
        for (coord, delay) in drag {
            post(WM_MOUSEMOVE,1,coord)?;
            sleep(Duration::from_secs_f64(delay));
        }
        sleep(Duration::from_secs_f64(hold));
        Ok::<(),String>(())
    })();
    let release = post(WM_LBUTTONUP,0,end);
    let _ = post(WM_CAPTURECHANGED,0,0);
    if operation == "press" { let _ = post(WM_MOUSEMOVE,0,end); }
    result.and(release)
}

/// OpenCV TM_CCOEFF_NORMED: subtract each channel's mean independently.
pub fn match_rgb(src: &[u8], w: usize, h: usize, tpl: &[u8], tw: usize, th: usize) -> Result<(f64,usize,usize),String> {
    if src.len()!=image_len(w,h)? || tpl.len()!=image_len(tw,th)? || tw>w || th>h { return Err("invalid match dimensions".into()); }
    let pixels = (tw*th) as f64;
    let mut means = [0.0;3];
    for p in tpl.chunks_exact(3) { for c in 0..3 { means[c]+=p[c] as f64/pixels; } }
    let centered: Vec<f64> = tpl.iter().enumerate().map(|(i,v)| *v as f64-means[i%3]).collect();
    let variance: f64 = centered.iter().map(|v| v*v).sum();
    if variance <= f64::EPSILON { return Err("flat template".into()); }
    let mut best = (-1.0,0,0);
    for y in 0..=h-th { for x in 0..=w-tw {
        let (mut sum,mut square,mut dot) = ([0.0;3],0.0,0.0);
        for ty in 0..th {
            let row = &src[((y+ty)*w+x)*3..((y+ty)*w+x+tw)*3];
            for (i,v) in row.iter().enumerate() {
                let v = *v as f64;
                sum[i%3]+=v; square+=v*v; dot+=v*centered[ty*tw*3+i];
            }
        }
        let sv = (square-sum.iter().map(|s| s*s/pixels).sum::<f64>()).max(0.0);
        let score = if sv <= f64::EPSILON { 0.0 } else { (dot/(variance*sv).sqrt()).clamp(-1.0,1.0) };
        if score > best.0 { best=(score,x,y); }
    } }
    Ok(best)
}

#[cfg(windows)]
fn capture(hwnd: usize, w: usize, h: usize, client: bool) -> Result<Vec<u8>,String> {
    capture_pixels(hwnd, (w, h), (w, h), client)
}

#[cfg(windows)]
pub(crate) fn capture_preview(hwnd: usize, pid: u32) -> Result<(usize, usize, Vec<u8>), String> {
    use windows_sys::Win32::{
        Foundation::RECT,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    };

    let mut owner = 0;
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe {
        if GetWindowThreadProcessId(hwnd as _, &mut owner) == 0 || owner != pid {
            return Err("任务窗口已关闭，等待重新绑定…".into());
        }
        if IsIconic(hwnd as _) != 0 {
            return Err("窗口已最小化，请恢复窗口".into());
        }
        let dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let available = GetClientRect(hwnd as _, &mut rect) != 0;
        if !dpi.is_null() {
            SetThreadDpiAwarenessContext(dpi);
        }
        if !available || rect.right <= 0 || rect.bottom <= 0 {
            return Err("任务窗口暂时没有可用画面".into());
        }
    }
    let (width, height) = (rect.right as usize, rect.bottom as usize);
    let scale = (640.0 / width as f64).min(360.0 / height as f64).min(1.0);
    let output = (
        ((width as f64 * scale).round() as usize).max(1),
        ((height as f64 * scale).round() as usize).max(1),
    );
    let pixels = capture_pixels(hwnd, (width, height), output, true)
        .map_err(|_| "无法读取任务窗口画面".to_owned())?;
    if pixels.iter().all(|&channel| channel == 0) {
        return Err("任务窗口画面为黑屏，等待恢复…".into());
    }
    unsafe {
        if GetWindowThreadProcessId(hwnd as _, &mut owner) == 0 || owner != pid {
            return Err("任务窗口已关闭，等待重新绑定…".into());
        }
    }
    Ok((output.0, output.1, pixels))
}

#[cfg(not(windows))]
pub(crate) fn capture_preview(_: usize, _: u32) -> Result<(usize, usize, Vec<u8>), String> {
    Err("当前平台无法预览任务窗口".into())
}

#[cfg(windows)]
fn capture_pixels(
    hwnd: usize, source_size: (usize, usize), size: (usize, usize), client: bool,
) -> Result<Vec<u8>, String> {
    let mut rgb = vec![0; image_len(size.0, size.1)?];
    gdi::capture(hwnd, source_size, size, client, &mut rgb)?;
    Ok(rgb)
}

pub(crate) fn release_preview_capture() {
    #[cfg(windows)]
    gdi::clear();
}

#[cfg(not(windows))]
fn capture(_:usize,_:usize,_:usize,_:bool)->Result<Vec<u8>,String> { Err("Windows capture unavailable".into()) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_channels_and_exact_location() {
        let src:Vec<u8>=(0..7*5*3).map(|i| ((i*i+17*i)%251) as u8).collect();
        let tpl:Vec<u8>=(0..2).flat_map(|y| src[((y+1)*7+3)*3..((y+1)*7+5)*3].to_vec()).collect();
        let (score,x,y)=match_rgb(&src,7,5,&tpl,2,2).unwrap();
        assert!(score>0.999999); assert_eq!((x,y),(3,1));
    }
    #[test]
    fn invalid_frames_and_flat_templates_fail() {
        assert!(match_rgb(&[0;12],2,2,&[0;3],1,1).is_err());
        assert!(match_rgb(&[0;11],2,2,&[1,2,3],1,1).is_err());
        assert!(execute(&json!({"command":"match","width":2,"height":2,"template_width":2,"template_height":2}),&[],&mut ocr::OcrEngine::default(),&mut vision::Matcher::default()).is_err());
    }
    #[test]
    fn invalid_handle_is_an_error() {
        assert!(capture(0,2,2,true).is_err());
        assert!(desktop_press(0,12,9,0.01).is_err());
    }
}
