//! One background thread that writes state files, so that no other thread waits for the disk.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use crate::state::{StateError, StateFolder};

#[derive(Clone, Debug)]
enum Operation {
    Replace(Vec<u8>),
    Append(Vec<u8>),
    Remove,
}

impl Operation {
    /// The one operation that has the effect of both.
    fn then(self, next: Self) -> Self {
        match (self, next) {
            (Self::Replace(mut data), Self::Append(more)) => {
                data.extend(more);
                Self::Replace(data)
            }
            (Self::Append(mut data), Self::Append(more)) => {
                data.extend(more);
                Self::Append(data)
            }
            (Self::Remove, Self::Append(data)) => Self::Replace(data),
            (_, next) => next,
        }
    }
}

#[derive(Debug)]
struct Job {
    folder: StateFolder,
    name: String,
    operation: Operation,
}

impl Job {
    fn is_for(&self, folder: &StateFolder, name: &str) -> bool {
        self.folder == *folder && self.name == name
    }

    fn run(&self) -> Result<(), StateError> {
        match &self.operation {
            Operation::Replace(data) => self.folder.replace(&self.name, data),
            Operation::Append(data) => self.folder.append(&self.name, data),
            Operation::Remove => self.folder.remove(&self.name),
        }
    }
}

#[derive(Default)]
struct Queue {
    /// Oldest first. Each file has at most one waiting job.
    waiting: VecDeque<Job>,
    active: Option<Arc<Job>>,
    error: Option<String>,
    closing: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, queue: MutexGuard<'a, Queue>) -> MutexGuard<'a, Queue> {
        self.changed
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self) {
        let mut queue = self.queue();
        loop {
            let Some(job) = queue.waiting.pop_front() else {
                if queue.closing {
                    return;
                }
                queue = self.wait(queue);
                continue;
            };
            let job = Arc::new(job);
            queue.active = Some(job.clone());
            drop(queue);
            let result = job.run();
            queue = self.queue();
            queue.active = None;
            if let Err(error) = result {
                queue
                    .error
                    .get_or_insert_with(|| format!("Could not save {error}"));
            }
            self.changed.notify_all();
        }
    }
}

/// The queue of the writer thread. Its end waits until all data is on the disk.
pub struct StateWriter {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl StateWriter {
    pub fn start() -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        let thread = thread::Builder::new()
            .name("state-writer".into())
            .spawn(move || worker.work())?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    fn push(&self, folder: &StateFolder, name: &str, operation: Operation) {
        let mut queue = self.shared.queue();
        // Join the changes of one file.
        let operation = match queue
            .waiting
            .iter()
            .position(|job| job.is_for(folder, name))
        {
            Some(index) => {
                let old = queue
                    .waiting
                    .remove(index)
                    .expect("the index is from this queue");
                old.operation.then(operation)
            }
            None => operation,
        };
        queue.waiting.push_back(Job {
            folder: folder.clone(),
            name: name.to_owned(),
            operation,
        });
        self.shared.changed.notify_all();
    }

    pub fn replace(&self, folder: &StateFolder, name: &str, data: impl Into<Vec<u8>>) {
        self.push(folder, name, Operation::Replace(data.into()));
    }

    pub fn append(&self, folder: &StateFolder, name: &str, data: impl Into<Vec<u8>>) {
        self.push(folder, name, Operation::Append(data.into()));
    }

    pub fn remove(&self, folder: &StateFolder, name: &str) {
        self.push(folder, name, Operation::Remove);
    }

    /// Read a file with all changes that are still in the queue.
    pub fn read(&self, folder: &StateFolder, name: &str) -> Result<Option<Vec<u8>>, StateError> {
        let mut queue = self.shared.queue();
        loop {
            let active = queue
                .active
                .as_deref()
                .filter(|job| job.is_for(folder, name));
            let newest = queue
                .waiting
                .iter()
                .find(|job| job.is_for(folder, name))
                .or(active);
            match newest.map(|job| &job.operation) {
                None => break,
                Some(Operation::Replace(data)) => return Ok(Some(data.clone())),
                Some(Operation::Remove) => return Ok(None),
                Some(Operation::Append(_)) => queue = self.shared.wait(queue),
            }
        }
        drop(queue);
        folder.read(name)
    }

    /// Wait until all data is on the disk. The result is the first error that nobody saw.
    pub fn flush(&self) -> Result<(), String> {
        let mut queue = self.shared.queue();
        while queue.active.is_some() || !queue.waiting.is_empty() {
            queue = self.shared.wait(queue);
        }
        queue.error.take().map_or(Ok(()), Err)
    }

    /// The first error since the last call.
    pub fn take_error(&self) -> Option<String> {
        self.shared.queue().error.take()
    }
}

impl Drop for StateWriter {
    fn drop(&mut self) {
        self.shared.queue().closing = true;
        self.shared.changed.notify_all();
        if let Some(thread) = self.thread.take() {
            // The thread has no code that can panic.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, StateFolder, StateWriter) {
        let root = tempfile::tempdir().unwrap();
        let folder = StateFolder::create(root.path().join("state")).unwrap();
        (root, folder, StateWriter::start().unwrap())
    }

    #[test]
    fn a_read_sees_the_queue() {
        let (_root, folder, writer) = setup();
        for i in 0..50 {
            writer.replace(&folder, "a", i.to_string());
            assert_eq!(
                writer.read(&folder, "a").unwrap().unwrap(),
                i.to_string().as_bytes()
            );
            writer.append(&folder, "b", b"x");
        }
        assert_eq!(writer.read(&folder, "b").unwrap().unwrap(), [b'x'; 50]);
        writer.remove(&folder, "a");
        assert_eq!(writer.read(&folder, "a").unwrap(), None);
        writer.append(&folder, "a", b"new");
        writer.flush().unwrap();
        assert_eq!(folder.read("a").unwrap().unwrap(), b"new");
    }

    #[test]
    fn the_end_writes_all_data() {
        let (_root, folder, writer) = setup();
        for i in 0..20 {
            writer.replace(&folder, &format!("f{i}"), b"1");
        }
        drop(writer);
        assert!((0..20).all(|i| folder.read(&format!("f{i}")).unwrap().is_some()));
    }

    #[test]
    fn the_first_error_is_reported_once() {
        let (_root, folder, writer) = setup();
        std::fs::create_dir(folder.file("a")).unwrap();
        writer.replace(&folder, "a", b"1");
        let error = writer.flush().unwrap_err();
        assert!(
            error.starts_with("Could not save ") && error.contains("/a: "),
            "{error}"
        );
        assert_eq!(writer.take_error(), None);
        writer.replace(&folder, "b", b"1");
        writer.flush().unwrap();
    }

    #[test]
    fn operations_join() {
        use Operation::*;
        let text = |operation| match operation {
            Replace(data) => format!("={}", String::from_utf8(data).unwrap()),
            Append(data) => format!("+{}", String::from_utf8(data).unwrap()),
            Remove => "-".to_owned(),
        };
        assert_eq!(text(Append(b"a".into()).then(Append(b"b".into()))), "+ab");
        assert_eq!(text(Replace(b"a".into()).then(Append(b"b".into()))), "=ab");
        assert_eq!(text(Remove.then(Append(b"b".into()))), "=b");
        assert_eq!(text(Append(b"a".into()).then(Remove)), "-");
        assert_eq!(text(Append(b"a".into()).then(Replace(b"b".into()))), "=b");
    }
}
