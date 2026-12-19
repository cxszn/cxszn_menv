use super::*;
use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

#[test]
#[ignore = "only run in an isolated copy of the test executable"]
fn child() {
    std::io::stdin().read_line(&mut String::new()).unwrap();
}

struct Fixture {
    root: PathBuf,
    children: Vec<Child>,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "menv PHP processes-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        Self {
            root,
            children: Vec::new(),
        }
    }

    fn spawn(&mut self, relative: &str) -> u32 {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(std::env::current_exe().unwrap(), &path).unwrap();
        let child = Command::new(path)
            .args(["--ignored", "--exact", "php_processes::tests::child"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        self.children.push(child);
        pid
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for child in &mut self.children {
            child.wait().unwrap();
        }
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn stops_only_confirmed_direct_php_images_in_the_exact_directory() {
    let mut f = Fixture::new();
    let directory = f.root.join("8.4.29");
    let pid = f.spawn(r"8.4.29\php.exe");
    f.spawn(r"8.4.290\php.exe");
    f.spawn(r"8.4.29\ext\php.exe");
    f.spawn(r"8.4.29\php-helper.exe");
    let processes = list(&directory).unwrap();
    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0].pid, pid);
    assert_eq!(processes[0].executable, "php.exe");
    assert!(processes[0].created_at.parse::<u64>().unwrap() > 0);
    let mut stale = processes.clone();
    stale[0].created_at = "1".into();
    assert!(matches!(
        stop(&directory, &stale),
        Err(PortError::PhpProcessesChanged)
    ));
    assert_eq!(list(&directory).unwrap(), processes);

    f.spawn(r"8.4.29\php-cgi.exe");
    assert!(matches!(
        stop(&directory, &processes),
        Err(PortError::PhpProcessesChanged)
    ));
    let processes = list(&directory).unwrap();
    assert_eq!(processes.len(), 2);
    assert!(processes[0].pid < processes[1].pid);
    assert!(f
        .children
        .iter_mut()
        .all(|c| c.try_wait().unwrap().is_none()));
    stop(&directory, &processes).unwrap();
    assert!(f.children[0].try_wait().unwrap().is_some());
    assert!(f.children[4].try_wait().unwrap().is_some());
    assert!(f.children[1..4]
        .iter_mut()
        .all(|c| c.try_wait().unwrap().is_none()));
    assert!(list(&directory).unwrap().is_empty());
}

#[test]
fn skips_confirmed_processes_that_already_exited() {
    let mut f = Fixture::new();
    f.spawn("phpdbg.exe");
    f.spawn("php-win.exe");
    let approved = list(&f.root).unwrap();
    assert_eq!(approved.len(), 2);
    f.children[0].wait().unwrap();
    stop(&f.root, &approved).unwrap();
    assert!(f.children[1].try_wait().unwrap().is_some());
}
