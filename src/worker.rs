use std::{process::Child, thread};

pub(crate) fn spawn(stack_bytes: usize, task: impl FnOnce() + Send + 'static) {
    thread::Builder::new()
        .stack_size(stack_bytes)
        .spawn(task)
        .expect("failed to spawn worker thread");
}

pub(crate) fn reap(mut child: Child) {
    spawn(64 * 1024, move || {
        let _ = child.wait();
    });
}
