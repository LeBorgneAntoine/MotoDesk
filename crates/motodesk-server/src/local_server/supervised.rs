//! The tasks meant to last as long as the service: sync, automatic backups, keeping up with
//! the other PCs. Nobody waits for them, so one that crashed would stop for good without a
//! word. [`spawn`] starts it again, and tells the shop.

use std::future::Future;
use std::time::Duration;

use tokio::time::Instant;

use crate::notify;

/// The pause before a task is started again. It doubles when the next crash follows closely, so
/// that one which crashes at once each time neither spins nor fills the log.
const FIRST_PAUSE: Duration = Duration::from_secs(5);
const LONGEST_PAUSE: Duration = Duration::from_secs(10 * 60);
/// A task that ran this long before crashing is given the first pause again.
const SETTLED: Duration = Duration::from_secs(30 * 60);

/// What is said of a task when it crashes.
#[derive(Clone, Copy)]
pub struct Task {
    /// The key of its notice, such as `task.sync`.
    pub key: &'static str,
    /// In French: this is read at the counter.
    pub title: &'static str,
}

/// Run the future `start` makes until it ends by itself; after a crash, make another one.
/// What the crash was, and where, is already in the log (`logs`).
pub fn spawn<F, Fut>(task: Task, start: F)
where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(keep(task, FIRST_PAUSE, start));
}

async fn keep<F, Fut>(task: Task, first_pause: Duration, start: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let mut pause = first_pause;
    loop {
        let started = Instant::now();
        // A task of its own, so that its crash ends there. Anything but a crash is the end: it
        // returned, or the service is stopping.
        match tokio::spawn(start()).await {
            Err(lost) if lost.is_panic() => {}
            _ => return,
        }
        if started.elapsed() >= SETTLED {
            pause = first_pause;
        }
        tracing::error!(task = task.key, pause_seconds = pause.as_secs(), "a background task crashed; it starts again after a pause");
        notify::post(
            task.key,
            notify::Level::Warning,
            task.title,
            "Motodesk relance cette tâche tout seul. Si ce message revient, redémarrez l'application et joignez les journaux (Paramètres › Sauvegardes › Diagnostic) à votre demande d'aide.",
        );
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    use super::*;

    const TASK: Task = Task { key: "task.test", title: "Essai" };

    #[tokio::test]
    async fn a_task_that_crashes_is_started_again_until_it_ends_by_itself() {
        let starts = Arc::new(AtomicU32::new(0));
        let counted = starts.clone();
        let run = keep(TASK, Duration::from_millis(5), move || {
            let counted = counted.clone();
            async move {
                if counted.fetch_add(1, Ordering::SeqCst) < 2 {
                    panic!("on purpose, for the test");
                }
            }
        });
        tokio::time::timeout(Duration::from_secs(10), run).await.expect("it ends once the task does");
        assert_eq!(starts.load(Ordering::SeqCst), 3, "two crashes, then the run that ends");
    }
}
