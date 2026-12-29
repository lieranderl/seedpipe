# Seedpipe patch

Source pinned to librqbit-dualstack-sockets 0.7.0 from crates.io.

`BindDevice::bind_sref` called socket2's `bind_device` (SO_BINDTODEVICE) on
every Unix but macOS, and socket2 has it only on Linux, Android and Fuchsia,
so the crate did not compile for FreeBSD and the other BSDs. The patch limits
that path to those three systems; elsewhere (Windows, the BSDs) binding to an
interface returns `Error::BindDeviceNotSupported`, as it already did on
Windows.

`UdpSocket::bind_udp` on `[::]` failed where the system has no IPv6 (disabled in
the kernel, or not allowed to the process) or no dual-stack sockets (OpenBSD).
librqbit-tracker-comms binds its one UDP socket that way and offers no other, so
seedpipe asked no tracker there, HTTP ones included. The patch binds `0.0.0.0`
on the same port instead when a dual-stack socket was asked for and the error
says the system has none. A port in use still fails.

A UDP socket on port 0 no longer sets SO_REUSEADDR (unless `reuseport` is asked
for). On Linux two sockets that both set it can be given the same port, and the
newer one then takes the other's packets: seedpipe's tracker socket stopped
hearing answers, rarely, when another program or another of its own sockets
got its port.

Nothing else changes.
It also renames an unused parameter on Windows (`_name`), which warned once the crate became a path dependency.
