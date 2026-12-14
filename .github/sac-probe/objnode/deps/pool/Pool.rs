//! r15/L: a node that owns a multi-thread runtime of tokio and shuts it down in its `Drop`: the
//! runtime's worker threads are threads the image started, so the image is held until they
//! end. `--cfg pool_background`: the `Drop` does not wait for the workers
//! (`shutdown_background`), so they run code of the image after the node is gone.
use probe_sdk::Node;

pub struct Pool {
    rt: Option<tokio::runtime::Runtime>,
}

impl Default for Pool {
    fn default() -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).build().expect("a runtime of tokio");
        Pool { rt: Some(rt) }
    }
}

impl Node for Pool {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let x = input.first().copied().unwrap_or(0.0);
        let rt = self.rt.as_ref().expect("the runtime");
        // A task on a worker thread, and its answer.
        let v = rt.block_on(async move { tokio::spawn(async move { x + 1.0 }).await.expect("the task") });
        vec![v, rt.metrics().num_workers() as f32]
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            #[cfg(not(pool_background))]
            rt.shutdown_timeout(std::time::Duration::from_secs(30));
            #[cfg(pool_background)]
            rt.shutdown_background();
        }
    }
}
