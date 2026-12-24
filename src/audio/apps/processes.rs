//! Which process to listen to. Applications like Discord or a browser run
//! many, and any of them may be the one that plays.

#[cfg(test)]
mod tests;

/// Runs inside other applications and plays for them. Its own name would tell
/// the user nothing.
const EMBEDDED: &str = "msedgewebview2.exe";

/// Parents outlive nothing: the id of one that has ended may belong to another
/// process by now, so in theory the chain can even loop.
const MAX_DEPTH: usize = 32;

pub struct Process {
    pub id: u32,
    pub parent: u32,
    pub name: String,
}

pub struct Processes(Vec<Process>);

impl Processes {
    pub fn new(list: Vec<Process>) -> Self {
        Self(list)
    }

    fn get(&self, id: u32) -> Option<&Process> {
        self.0.iter().find(|process| process.id == id)
    }

    pub fn is_running(&self, id: u32, name: &str) -> bool {
        self.get(id).is_some_and(|process| is_named(process, name))
    }

    /// The process itself, then its parent and so on.
    fn line(&self, id: u32) -> impl Iterator<Item = &Process> {
        std::iter::successors(self.get(id), |process| {
            self.get(process.parent)
                .filter(|parent| parent.id != process.id)
        })
        .take(MAX_DEPTH)
    }

    /// The application a process that plays something belongs to.
    pub fn application(&self, id: u32) -> Option<&str> {
        self.line(id)
            .find(|process| !is_named(process, EMBEDDED))
            .map(|process| process.name.as_str())
    }

    /// The process whose tree is all of the application. If it was started
    /// more than once, the copy that has something to do with `playing`.
    pub fn root(&self, name: &str, playing: &[u32]) -> Option<u32> {
        let is_root = |process: &&Process| {
            is_named(process, name)
                && !self
                    .get(process.parent)
                    .is_some_and(|parent| is_named(parent, name))
        };
        let roots: Vec<u32> = self.0.iter().filter(is_root).map(|p| p.id).collect();
        roots
            .iter()
            .find(|root| {
                playing
                    .iter()
                    .any(|&id| self.line(id).any(|process| process.id == **root))
            })
            .or(roots.first())
            .copied()
    }
}

fn is_named(process: &Process, name: &str) -> bool {
    process.name.eq_ignore_ascii_case(name)
}
