from dataclasses import dataclass
from threading import RLock

import numpy as np
from rapidocr import RapidOCR


@dataclass
class BoxedResult:
    box: np.ndarray
    crop: object
    ocr_text: str
    score: float


class TextSystem:
    """Adapt RapidOCR output and calls to the OCR interface used by the project."""

    def __init__(
        self,
        use_angle_cls=False,
        box_thresh=0.6,
        unclip_ratio=1.6,
        rec_model_path=None,
        det_model_path=None,
        ort_providers=None,
    ):
        params = {
            "Global.text_score": 0.1,
            "Global.use_cls": bool(use_angle_cls),
            "Det.box_thresh": box_thresh,
            "Det.unclip_ratio": unclip_ratio,
            "EngineConfig.onnxruntime.use_cuda": False,
            "EngineConfig.onnxruntime.use_dml": False,
        }
        if rec_model_path:
            params["Rec.model_path"] = rec_model_path
        if det_model_path:
            params["Det.model_path"] = det_model_path
        self.engine = RapidOCR(params=params)
        self._lock = RLock()

    def set_char_whitelist(self, chars):
        raise NotImplementedError("RapidOCR does not expose runtime character whitelists")

    def ocr_single_line(self, image):
        with self._lock:
            original_use_det = self.engine.use_det
            original_use_cls = self.engine.use_cls
            try:
                result = self.engine(image, use_det=False, use_cls=False)
            finally:
                self.engine.update_params(
                    use_det=original_use_det,
                    use_cls=original_use_cls,
                )
        if not result or not result.txts:
            return "", 0.0
        return result.txts[0], float(result.scores[0])

    def detect_and_ocr(
        self,
        image,
        drop_score=0.5,
        unclip_ratio=None,
        box_thresh=None,
        vertical=False,
    ):
        with self._lock:
            engine = self.engine
            original_score = engine.text_score
            original_box_thresh = engine.cfg.Det.box_thresh
            original_unclip_ratio = engine.cfg.Det.unclip_ratio
            original_use_det = engine.use_det
            original_use_cls = engine.use_cls
            original_recognize_txt = engine.recognize_txt

            def rotate_tall_crops(crops):
                rotated = [
                    np.ascontiguousarray(np.rot90(crop))
                    if crop.shape[0] / max(crop.shape[1], 1) >= 1.5
                    else crop
                    for crop in crops
                ]
                return original_recognize_txt(rotated)

            try:
                if vertical:
                    engine.recognize_txt = rotate_tall_crops
                result = engine(
                    image,
                    use_det=True,
                    text_score=drop_score,
                    box_thresh=box_thresh,
                    unclip_ratio=unclip_ratio,
                )
                boxes = getattr(result, "boxes", None)
                texts = getattr(result, "txts", None)
                scores = getattr(result, "scores", None)
                if boxes is None or texts is None or scores is None:
                    return []
                return [
                    BoxedResult(np.asarray(box), None, text, float(score))
                    for box, text, score in zip(boxes, texts, scores)
                ]
            finally:
                engine.update_params(
                    text_score=original_score,
                    box_thresh=original_box_thresh,
                    unclip_ratio=original_unclip_ratio,
                    use_det=original_use_det,
                    use_cls=original_use_cls,
                )
                engine.recognize_txt = original_recognize_txt
