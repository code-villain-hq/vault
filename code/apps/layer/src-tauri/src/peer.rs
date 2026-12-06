//! Which pane is on the other end of a loopback connection, asked of the
//! kernel (MCP-9).
//!
//! The MCP server used to take the caller's word for it, in a header the
//! agent fills in. Every agent holds the server's token, so one that was led
//! astray could name the Henchman. Nothing an agent can write says whose
//! socket it is; the kernel does. A pane's agent, and everything it starts,
//! descend from the process Layer started for it, so the pane is the one
//! whose process tree holds the socket the request came in on.
//!
//! Environment variables would not do instead: `ps -E` shows another
//! process's environment to the same user, and agents run as that user.

use std::collections::HashSet;

/// Panes looked at, at most: more than Layer ever runs at once.
const MAX_PANES: usize = 64;
/// Processes looked at under one pane, so a fork bomb in a pane cannot make
/// every request slow.
const MAX_PROCESSES: usize = 4096;

/// The pane that owns the connection from `peer_port` to `server_port`, from
/// each running pane with its root process. The pane `hint` names, which is
/// what the CLI says it is, is asked first; that saves the walk through
/// the others, and is not believed: another pane that owns the socket is the
/// answer. None when no pane's processes hold the socket, as for a CLI run by
/// hand.
pub fn pane_of(panes: &[(String, u32)], hint: Option<&str>, peer_port: u16, server_port: u16) -> Option<String> {
    let owns = |root: u32| {
        let tree = tree(root);
        owns_socket(&tree, peer_port, server_port)
    };
    if let Some((id, root)) = hint.and_then(|h| panes.iter().find(|(id, _)| id == h)) {
        if owns(*root) {
            return Some(id.clone());
        }
    }
    panes
        .iter()
        .take(MAX_PANES)
        .filter(|(id, _)| Some(id.as_str()) != hint)
        .find(|(_, root)| owns(*root))
        .map(|(id, _)| id.clone())
}

/// `root` and every process below it.
fn tree(root: u32) -> Vec<i32> {
    let mut seen = HashSet::from([root as i32]);
    let mut all = vec![root as i32];
    let mut next = 0;
    while next < all.len() && all.len() < MAX_PROCESSES {
        let parent = all[next];
        next += 1;
        for child in children(parent) {
            if seen.insert(child) {
                all.push(child);
            }
        }
    }
    all
}

/// `PROC_PPID_ONLY`, which libc lacks.
const PROC_PPID_ONLY: u32 = 6;

fn children(parent: i32) -> Vec<i32> {
    // SAFETY: a null buffer asks only for the size.
    let size = unsafe { libc::proc_listpids(PROC_PPID_ONLY, parent as u32, std::ptr::null_mut(), 0) };
    if size <= 0 {
        return Vec::new();
    }
    // Room for some that start between the two calls.
    let mut pids = vec![0i32; size as usize / std::mem::size_of::<i32>() + 16];
    let bytes = (pids.len() * std::mem::size_of::<i32>()) as i32;
    // SAFETY: the buffer is `bytes` long and the kernel writes no more.
    let got = unsafe { libc::proc_listpids(PROC_PPID_ONLY, parent as u32, pids.as_mut_ptr().cast(), bytes) };
    if got <= 0 {
        return Vec::new();
    }
    pids.truncate(got as usize / std::mem::size_of::<i32>());
    pids.retain(|p| *p > 0);
    pids
}

/// `PROC_PIDFDSOCKETINFO` and `SOCKINFO_TCP`, which libc lacks.
const PROC_PIDFDSOCKETINFO: i32 = 3;
const SOCKINFO_TCP: i32 = 2;

/// `struct socket_fdinfo` of `<sys/proc_info.h>`, as far as it is read. The
/// union is sized to its largest member (`un_sockinfo`, 528 bytes), for the
/// kernel's size check; a TCP socket's `in_sockinfo` is at its start.
#[repr(C)]
struct SocketFdInfo {
    /// `proc_fileinfo`.
    file: [u64; 3],
    /// `vinfo_stat`.
    stat: [u64; 17],
    so: u64,
    pcb: u64,
    kind_type: [i32; 3],
    shorts: [u16; 8],
    oobmark: u32,
    /// Two `sockbuf_info`.
    buffers: [u32; 12],
    kind: i32,
    reserved: u32,
    /// `insi_fport` and `insi_lport`, then the rest of the union.
    ports: [i32; 2],
    rest: [u64; 65],
}

fn owns_socket(pids: &[i32], local: u16, foreign: u16) -> bool {
    pids.iter().any(|pid| pid_owns_socket(*pid, local, foreign))
}

fn pid_owns_socket(pid: i32, local: u16, foreign: u16) -> bool {
    // SAFETY: a null buffer asks only for the size.
    let size = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if size <= 0 {
        return false;
    }
    let mut fds = vec![
        libc::proc_fdinfo { proc_fd: 0, proc_fdtype: 0 };
        size as usize / std::mem::size_of::<libc::proc_fdinfo>() + 16
    ];
    let bytes = (fds.len() * std::mem::size_of::<libc::proc_fdinfo>()) as i32;
    // SAFETY: the buffer is `bytes` long and the kernel writes no more.
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), bytes) };
    if got <= 0 {
        return false;
    }
    fds.truncate(got as usize / std::mem::size_of::<libc::proc_fdinfo>());
    fds.iter().filter(|fd| fd.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32).any(|fd| {
        // SAFETY: all-zero is a valid value of every field.
        let mut info: SocketFdInfo = unsafe { std::mem::zeroed() };
        let want = std::mem::size_of::<SocketFdInfo>() as i32;
        // SAFETY: `info` is `want` bytes, the size the kernel checks for.
        let got = unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, PROC_PIDFDSOCKETINFO, (&raw mut info).cast(), want) };
        // The ports are ints holding a network-order short.
        got == want
            && info.kind == SOCKINFO_TCP
            && u16::from_be(info.ports[1] as u16) == local
            && u16::from_be(info.ports[0] as u16) == foreign
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    fn connected() -> (TcpListener, TcpStream, u16, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = listener.local_addr().unwrap().port();
        let stream = TcpStream::connect(("127.0.0.1", server)).unwrap();
        let client = stream.local_addr().unwrap().port();
        (listener, stream, client, server)
    }

    #[test]
    fn the_socket_layout_is_the_size_the_kernel_expects() {
        assert_eq!(std::mem::size_of::<SocketFdInfo>(), 792);
        assert_eq!(std::mem::offset_of!(SocketFdInfo, kind), 24 + 232);
        assert_eq!(std::mem::offset_of!(SocketFdInfo, ports), 240 + 24);
    }

    #[test]
    fn a_process_is_found_to_own_the_socket_it_connected_with() {
        let (_listener, _stream, client, server) = connected();
        let me = std::process::id() as i32;
        assert!(owns_socket(&[me], client, server));
        assert!(!owns_socket(&[me], client.wrapping_add(1), server));
        assert!(!owns_socket(&[me], client, server.wrapping_add(1)));
        assert!(!owns_socket(&[me], server, client), "the accepting end is not the caller");
    }

    #[test]
    fn a_pane_is_the_one_whose_tree_holds_the_socket_whatever_the_header_says() {
        let (_listener, _stream, client, server) = connected();
        let mut other = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let panes = vec![("elsewhere".to_string(), other.id()), ("here".to_string(), std::process::id())];
        assert_eq!(pane_of(&panes, None, client, server).as_deref(), Some("here"));
        assert_eq!(pane_of(&panes, Some("here"), client, server).as_deref(), Some("here"));
        assert_eq!(
            pane_of(&panes, Some("elsewhere"), client, server).as_deref(),
            Some("here"),
            "a named pane is not believed"
        );
        assert_eq!(pane_of(&panes[..1], Some("elsewhere"), client, server), None);
        assert_eq!(pane_of(&panes, None, client.wrapping_add(1), server), None);
        let _ = other.kill();
        let _ = other.wait();
    }

    #[test]
    fn a_process_started_by_a_pane_belongs_to_it() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let tree = tree(std::process::id());
        assert!(tree.contains(&(child.id() as i32)));
        let _ = child.kill();
        let _ = child.wait();
    }
}
