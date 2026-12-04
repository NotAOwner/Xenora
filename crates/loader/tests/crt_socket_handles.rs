// SPDX-License-Identifier: GPL-3.0-or-later

//! CRT descriptors over Winsock sockets (issue #1498).
//!
//! `_open_osfhandle` takes ownership of a kernel handle on Windows, and a
//! socket is a kernel handle there. Here the socket lives in the Winsock
//! table, so the interop records the endpoint in the CRT descriptor table and
//! routes descriptor reads, writes and the final close to the same loopback
//! machinery the `send`, `recv` and `closesocket` services drive. The tests
//! below call the real registry through translated guest code; they do not
//! mock the socket layer.
//!
//! Expected bytes are written by the test itself and are not read back
//! through the code under test to produce the expectation.

mod support;

use support::*;

const WS2: &str = "ws2_32.dll";
const UCRT: &str = "ucrtbase.dll";

const IMPORTS: &[(&str, &str)] = &[
    (WS2, "WSAStartup"),
    (WS2, "WSASocketW"),
    (WS2, "bind"),
    (WS2, "listen"),
    (WS2, "connect"),
    (WS2, "accept"),
    (WS2, "send"),
    (WS2, "recv"),
    (WS2, "closesocket"),
    (WS2, "sendto"),
    (WS2, "recvfrom"),
    (WS2, "ioctlsocket"),
    (WS2, "WSAGetLastError"),
    (WS2, "WSACleanup"),
    (UCRT, "_open_osfhandle"),
    (UCRT, "_get_osfhandle"),
    (UCRT, "_read"),
    (UCRT, "_write"),
    (UCRT, "_close"),
    (UCRT, "_dup"),
    (UCRT, "_dup2"),
    (UCRT, "__acrt_iob_func"),
    (UCRT, "fclose"),
    (UCRT, "_errno"),
];

const AF_INET: u64 = 2;
const SOCK_STREAM: u64 = 1;
const SOCK_DGRAM: u64 = 2;
const IPPROTO_TCP: u64 = 6;
const IPPROTO_UDP: u64 = 17;
const FIONREAD: u64 = 0x4004_667F;
const INVALID_SOCKET: u64 = u64::MAX;
const O_BINARY: u64 = 0x8000;

const EBADF: u32 = 9;
const EAGAIN: u32 = 11;

const ADDRESS: u64 = SCRATCH + 0x200;
const WSADATA: u64 = SCRATCH + 0x800;
const BUFFER: u64 = SCRATCH + 0x400;
const PEER: u64 = SCRATCH + 0x600;

fn guest() -> Guest {
    Guest::new(IMPORTS, &[])
}

fn start(guest: &mut Guest) {
    assert_eq!(guest.call("WSAStartup", &[0x0202, WSADATA]), 0);
}

/// A `sockaddr_in` for 127.0.0.1 at `port`. The family and port are little-
/// and big-endian respectively, as `winsock2.h` defines `sockaddr_in`.
fn address_at(guest: &mut Guest, port: u16) -> u64 {
    let mut bytes = [0u8; 16];
    bytes[0..2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
    bytes[2..4].copy_from_slice(&port.to_be_bytes());
    bytes[4..8].copy_from_slice(&[127, 0, 0, 1]);
    guest.memory.write_bytes(ADDRESS, &bytes).unwrap();
    ADDRESS
}

/// Create a listening byte-stream endpoint and one accepted connection in
/// this single guest process, and return `(listener, client, server)`.
fn loopback_pair(guest: &mut Guest) -> (u64, u64, u64) {
    loopback_pair_at(guest, 8080)
}

fn loopback_pair_at(guest: &mut Guest, port: u16) -> (u64, u64, u64) {
    let address = address_at(guest, port);
    let listener = guest.call("WSASocketW", &[AF_INET, SOCK_STREAM, IPPROTO_TCP, 0, 0, 0]);
    assert_ne!(listener, INVALID_SOCKET, "listener socket");
    assert_eq!(guest.call("bind", &[listener, address, 16]), 0, "bind");
    assert_eq!(guest.call("listen", &[listener, 1]), 0, "listen");
    let client = guest.call("WSASocketW", &[AF_INET, SOCK_STREAM, IPPROTO_TCP, 0, 0, 0]);
    assert_ne!(client, INVALID_SOCKET, "client socket");
    assert_eq!(guest.call("connect", &[client, address, 16]), 0, "connect");
    let server = guest.call("accept", &[listener, 0, 0]);
    assert_ne!(server, INVALID_SOCKET, "accept");
    (listener, client, server)
}

fn errno(guest: &mut Guest) -> u32 {
    let address = guest.call("_errno", &[]);
    guest.u32_at(address)
}

fn put(guest: &mut Guest, at: u64, bytes: &[u8]) {
    guest.memory.write_bytes(at, bytes).unwrap();
}

fn get(guest: &mut Guest, at: u64, len: usize) -> Vec<u8> {
    let mut bytes = vec![0; len];
    guest.memory.read_bytes(at, &mut bytes).unwrap();
    bytes
}

#[test]
fn a_socket_descriptor_carries_bytes_both_ways_and_closes_the_endpoint() {
    let mut guest = guest();
    start(&mut guest);
    let (listener, client, server) = loopback_pair(&mut guest);
    let _ = listener;

    let fd = guest.call("_open_osfhandle", &[client, O_BINARY]) as i32;
    assert!(fd >= 3, "the CRT allocates a fresh descriptor, got {fd}");
    assert_eq!(
        guest.call("_get_osfhandle", &[fd as u64]),
        client,
        "_get_osfhandle is the exact inverse"
    );

    // Descriptor write reaches the accepted peer's receive queue.
    put(&mut guest, BUFFER, b"crt-to-socket");
    assert_eq!(guest.call("_write", &[fd as u64, BUFFER, 13]), 13, "_write");
    assert_eq!(guest.call("recv", &[server, PEER, 64, 0]), 13, "recv");
    assert_eq!(get(&mut guest, PEER, 13), b"crt-to-socket");

    // Peer send reaches the descriptor read.
    put(&mut guest, PEER, b"socket-to-crt");
    assert_eq!(guest.call("send", &[server, PEER, 13, 0]), 13, "send");
    assert_eq!(guest.call("_read", &[fd as u64, BUFFER, 64]), 13, "_read");
    assert_eq!(get(&mut guest, BUFFER, 13), b"socket-to-crt");

    // Closing the descriptor destroys the socket: the peer sees the orderly
    // end of the stream, and the descriptor is gone.
    assert_eq!(guest.call("_close", &[fd as u64]), 0, "_close");
    assert_eq!(guest.call("recv", &[server, PEER, 64, 0]), 0, "peer eof");
    assert_eq!(
        guest.call("_get_osfhandle", &[fd as u64]),
        u64::MAX,
        "a closed descriptor wraps no handle"
    );
    assert_eq!(errno(&mut guest), EBADF);
    assert_eq!(
        guest.call("_close", &[fd as u64]) as i32,
        -1,
        "a second close fails"
    );
    assert_eq!(errno(&mut guest), EBADF);
    assert_eq!(guest.call("closesocket", &[server]), 0);
}

#[test]
fn a_duplicated_socket_descriptor_keeps_the_endpoint_alive() {
    let mut guest = guest();
    start(&mut guest);
    let (listener, client, server) = loopback_pair(&mut guest);
    let _ = listener;

    let fd = guest.call("_open_osfhandle", &[client, O_BINARY]) as i32;
    let duplicate = guest.call("_dup", &[fd as u64]) as i32;
    assert!(duplicate >= 3 && duplicate != fd, "dup {duplicate} of {fd}");

    // Closing the original leaves the duplication owning the endpoint.
    assert_eq!(guest.call("_close", &[fd as u64]), 0);
    put(&mut guest, PEER, b"still-open");
    assert_eq!(guest.call("send", &[server, PEER, 10, 0]), 10);
    assert_eq!(guest.call("_read", &[duplicate as u64, BUFFER, 64]), 10);
    assert_eq!(get(&mut guest, BUFFER, 10), b"still-open");

    // The last descriptor destroys it, exactly once.
    assert_eq!(guest.call("_close", &[duplicate as u64]), 0);
    assert_eq!(guest.call("recv", &[server, PEER, 64, 0]), 0, "peer eof");
    assert_eq!(guest.call("closesocket", &[server]), 0);
}

/// Winsock and the CRT name one handle, with no reference count between
/// them: `closesocket` destroys the endpoint immediately and the open
/// descriptor becomes invalid, exactly as a closed kernel handle does on
/// Windows. The stale descriptor must then fail cleanly and still close
/// without a second destroy.
#[test]
fn closesocket_invalidates_an_open_descriptor_without_a_second_destroy() {
    let mut guest = guest();
    start(&mut guest);
    let (listener, client, server) = loopback_pair(&mut guest);
    let _ = listener;

    let fd = guest.call("_open_osfhandle", &[client, O_BINARY]) as i32;
    assert!(fd >= 3, "the CRT allocates a fresh descriptor, got {fd}");
    assert_eq!(
        guest.call("closesocket", &[client]),
        0,
        "the explicit handle close is the owning close"
    );
    assert_eq!(
        guest.call("recv", &[server, PEER, 64, 0]),
        0,
        "the peer sees the orderly end of the stream"
    );

    // The descriptor still names the numeric handle, but the endpoint is gone.
    assert_eq!(
        guest.call("_get_osfhandle", &[fd as u64]),
        client,
        "the descriptor still records the handle"
    );
    assert_eq!(
        guest.call("_read", &[fd as u64, BUFFER, 64]) as i32,
        -1,
        "a transfer on the invalidated descriptor fails"
    );
    assert_eq!(errno(&mut guest), EBADF);
    assert_eq!(
        guest.call("_close", &[fd as u64]),
        0,
        "closing the stale descriptor is a normal close"
    );
    assert_eq!(
        guest.call("_get_osfhandle", &[fd as u64]),
        u64::MAX,
        "a closed descriptor wraps no handle"
    );
    assert_eq!(guest.call("closesocket", &[server]), 0);
}

#[test]
fn a_handle_that_is_not_a_socket_or_kernel_object_is_refused() {
    let mut guest = guest();
    start(&mut guest);
    let fd = guest.call("_open_osfhandle", &[0x1234, O_BINARY]) as i32;
    assert_eq!(fd, -1, "unknown handle");
    assert_eq!(errno(&mut guest), EBADF);
}

#[test]
fn an_empty_socket_read_reports_would_block_not_end_of_file() {
    let mut guest = guest();
    start(&mut guest);
    let (listener, client, server) = loopback_pair(&mut guest);
    let _ = listener;

    let fd = guest.call("_open_osfhandle", &[client, O_BINARY]) as i32;
    assert_eq!(
        guest.call("_read", &[fd as u64, BUFFER, 64]) as i32,
        -1,
        "no queued bytes"
    );
    assert_eq!(errno(&mut guest), EAGAIN);
    assert_eq!(guest.call("_close", &[fd as u64]), 0);
    assert_eq!(guest.call("closesocket", &[server]), 0);
}

/// `_read` with a zero count returns zero without consuming a queued
/// datagram, as the UCRT does before it touches the handle's data.
#[test]
fn a_zero_length_socket_read_leaves_a_datagram_queued() {
    let mut guest = guest();
    start(&mut guest);
    let address = address_at(&mut guest, 8081);
    let server = guest.call("WSASocketW", &[AF_INET, SOCK_DGRAM, IPPROTO_UDP, 0, 0, 0]);
    let client = guest.call("WSASocketW", &[AF_INET, SOCK_DGRAM, IPPROTO_UDP, 0, 0, 0]);
    assert_ne!(server, INVALID_SOCKET, "datagram server");
    assert_ne!(client, INVALID_SOCKET, "datagram client");
    assert_eq!(guest.call("bind", &[server, address, 16]), 0, "bind");
    let fd = guest.call("_open_osfhandle", &[client, O_BINARY]) as i32;
    assert!(fd >= 3, "the CRT allocates a fresh descriptor, got {fd}");

    // The client's first send auto-binds it; the server learns its address
    // from the datagram and replies there.
    put(&mut guest, BUFFER, b"queued");
    assert_eq!(
        guest.call("sendto", &[client, BUFFER, 6, 0, address, 16]),
        6,
        "client sendto"
    );
    let from = SCRATCH + 0xa00;
    let from_length = SCRATCH + 0xa10;
    guest.memory.write_u32(from_length, 16).unwrap();
    assert_eq!(
        guest.call("recvfrom", &[server, PEER, 16, 0, from, from_length]),
        6,
        "server recvfrom"
    );
    assert_eq!(get(&mut guest, PEER, 6), b"queued");
    put(&mut guest, PEER, b"reply");
    assert_eq!(
        guest.call("sendto", &[server, PEER, 5, 0, from, 16]),
        5,
        "server reply"
    );

    // The reply is pending, and a zero-count read neither reports it nor
    // consumes it.
    let available = SCRATCH + 0xa20;
    assert_eq!(guest.call("ioctlsocket", &[client, FIONREAD, available]), 0);
    assert_eq!(guest.u32_at(available), 5, "one datagram pending");
    assert_eq!(
        guest.call("_read", &[fd as u64, BUFFER, 0]) as i32,
        0,
        "a zero-count read reads nothing"
    );
    assert_eq!(guest.call("ioctlsocket", &[client, FIONREAD, available]), 0);
    assert_eq!(
        guest.u32_at(available),
        5,
        "the datagram is still queued after the zero-count read"
    );

    // The next read delivers the message unchanged.
    assert_eq!(
        guest.call("_read", &[fd as u64, BUFFER, 16]) as i32,
        5,
        "the datum is received once"
    );
    assert_eq!(get(&mut guest, BUFFER, 5), b"reply");
    assert!(
        guest.call("_read", &[fd as u64, BUFFER, 16]) as i32 == -1,
        "the queue is empty"
    );
    assert_eq!(guest.call("_close", &[fd as u64]), 0);
    assert_eq!(guest.call("closesocket", &[server]), 0);
}

/// `fclose` of a standard stream that `_dup2` pointed at a socket must
/// destroy the endpoint when that descriptor was its last reference, not
/// just forget the descriptor.
#[test]
fn fclose_of_a_socket_wrapping_stdout_destroys_the_endpoint() {
    let mut guest = guest();
    start(&mut guest);
    let (listener, client, server) = loopback_pair_at(&mut guest, 8084);
    let _ = listener;

    let fd = guest.call("_open_osfhandle", &[client, O_BINARY]) as i32;
    assert!(fd >= 3, "the CRT allocates a fresh descriptor, got {fd}");
    assert_eq!(
        guest.call("_dup2", &[fd as u64, 1]) as i32,
        1,
        "stdout now wraps the socket"
    );
    // The standard descriptor is the last reference once the source closes.
    assert_eq!(guest.call("_close", &[fd as u64]), 0);
    let stdout = guest.call("__acrt_iob_func", &[1]);
    assert_ne!(stdout, 0, "stdout object");
    assert_eq!(guest.call("fclose", &[stdout]), 0, "fclose(stdout)");
    assert_eq!(
        guest.call("recv", &[server, PEER, 64, 0]),
        0,
        "the peer sees the orderly end"
    );
    assert_eq!(guest.call("closesocket", &[server]), 0);
}

/// `_dup2` closes the target descriptor first. When that target is the last
/// descriptor of a socket, the endpoint must be destroyed and its peer see
/// the orderly end of the stream.
#[test]
fn _dup2_replaces_a_socket_descriptor_and_destroys_its_endpoint() {
    let mut guest = guest();
    start(&mut guest);
    let (listener_one, client_one, server_one) = loopback_pair_at(&mut guest, 8082);
    let (listener_two, client_two, server_two) = loopback_pair_at(&mut guest, 8083);
    let _ = (listener_one, listener_two);

    let fd_one = guest.call("_open_osfhandle", &[client_one, O_BINARY]) as i32;
    let fd_two = guest.call("_open_osfhandle", &[client_two, O_BINARY]) as i32;
    assert!(fd_one >= 3 && fd_two >= 3 && fd_one != fd_two);

    assert_eq!(
        guest.call("_dup2", &[fd_one as u64, fd_two as u64]) as i32,
        fd_two,
        "_dup2 answers the target"
    );
    assert_eq!(
        guest.call("recv", &[server_two, PEER, 64, 0]),
        0,
        "the replaced endpoint's peer sees the orderly end"
    );
    assert_eq!(
        guest.call("_get_osfhandle", &[fd_two as u64]),
        client_one,
        "the target now wraps the source's endpoint"
    );

    // The replacement works, and closing the source leaves it owning the
    // endpoint.
    put(&mut guest, BUFFER, b"through-dup2");
    assert_eq!(guest.call("_write", &[fd_two as u64, BUFFER, 12]), 12);
    assert_eq!(guest.call("recv", &[server_one, PEER, 64, 0]), 12);
    assert_eq!(get(&mut guest, PEER, 12), b"through-dup2");
    assert_eq!(guest.call("_close", &[fd_one as u64]), 0);
    put(&mut guest, BUFFER, b"still-alive");
    assert_eq!(guest.call("_write", &[fd_two as u64, BUFFER, 11]), 11);
    assert_eq!(guest.call("recv", &[server_one, PEER, 64, 0]), 11);
    assert_eq!(get(&mut guest, PEER, 11), b"still-alive");

    // The last descriptor destroys it, and the peer sees the end.
    assert_eq!(guest.call("_close", &[fd_two as u64]), 0);
    assert_eq!(
        guest.call("recv", &[server_one, PEER, 64, 0]),
        0,
        "peer eof"
    );
    assert_eq!(guest.call("closesocket", &[server_one]), 0);
    assert_eq!(guest.call("closesocket", &[server_two]), 0);
}
