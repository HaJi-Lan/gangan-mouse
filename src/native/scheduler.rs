use crate::task_catalog::config_key;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize)]
pub(super) struct Schedule {
    rule: String,
    now: String,
    running: String,
    filter: String,
    allowed: HashSet<String>,
    scrolls_enabled: bool,
    scrolls_scheduled: bool,
    recovering: bool,
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct Task {
    command: String,
    // The adapter sends fixed-width, local ISO timestamps with microseconds.
    next_run: Option<String>,
    priority: i64,
}

fn promote(queue: &mut Vec<usize>, tasks: &[Task], command: &str) {
    if let Some(index) = queue.iter().position(|&index| tasks[index].command == command) {
        let task = queue.remove(index);
        queue.insert(0, task);
    }
}

fn fifo(queue: &mut Vec<usize>, tasks: &[Task]) {
    queue.sort_by_key(|&index| tasks[index].next_run.as_deref());
    promote(queue, tasks, "Restart");
}

pub(super) fn schedule(request: Schedule) -> Value {
    let tasks = &request.tasks;
    let mut invalid = Vec::new();
    let mut pending = Vec::new();
    let mut waiting = Vec::new();
    for (index, task) in tasks.iter().enumerate() {
        match task.next_run.as_deref() {
            None => invalid.push(index),
            Some(time) if time < request.now.as_str() => pending.push(index),
            Some(_) => waiting.push(index),
        }
    }

    match request.rule.as_str() {
        "Filter" => {
            let mut seen = HashSet::new();
            let mut ordered = Vec::new();
            let filter = request.filter.replace([' ', '\t', '\r', '\n'], "").to_lowercase();
            for selector in filter.split(['>', '＞', '﹥', '›', '˃', 'ᐳ', '❯']) {
                for &index in &pending {
                    let task = &tasks[index];
                    if task.command.to_lowercase() == selector
                        && seen.insert((&task.command, &task.next_run))
                    {
                        ordered.push(index);
                    }
                }
            }
            pending = ordered;
        }
        "FIFO" => fifo(&mut pending, tasks),
        "Priority" => {
            let mut groups = BTreeMap::<_, Vec<_>>::new();
            for index in pending.drain(..) {
                groups.entry(tasks[index].priority).or_default().push(index);
            }
            for mut group in groups.into_values() {
                fifo(&mut group, tasks);
                pending.extend(group);
            }
        }
        _ => {}
    }
    if !request.running.is_empty() {
        promote(&mut pending, tasks, &request.running);
    }
    let running = pending.first().is_some_and(|&index| tasks[index].command == request.running);
    waiting.sort_by_key(|&index| tasks[index].next_run.as_deref());
    invalid.extend(pending);
    let mut pending = invalid;

    let visible = |&index: &usize| {
        let command = &tasks[index].command;
        request.allowed.contains(&config_key(command))
            && match command.as_str() {
                "MemoryScrolls" => request.scrolls_enabled,
                "Exploration" | "RealmRaid" => !(request.scrolls_enabled && request.scrolls_scheduled),
                _ => true,
            }
    };
    pending.retain(visible);
    waiting.retain(visible);
    if request.recovering {
        pending.sort_by_key(|&index| tasks[index].command != "Restart");
    }
    json!({"ok":true, "pending":pending, "waiting":waiting, "running":running})
}
