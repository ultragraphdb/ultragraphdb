# longshore_wal

A write-ahead log for programs that keep their own state: logs of entries
in op order, in a format the program declares, written without copies and
checked on restart. One API runs on `io_uring`, on the portable
`kqueue`/`epoll` backend, and in the simulator with its disk faults and
power loss.

`Logs` is a set of logs that share one pool file of chunks, so one sync
makes every log of the set durable. It is driven from the caller's own
loop like `longshore_file`'s `Files` and `longshore_tcp`'s `Net`, borrows
the I/O backend on each call and never waits. Nothing allocates after the
set is built.

`docs/wal.md` describes the API, sizing, the format, the pool on disk,
durability, and what opening reports and what its user does with it.

Not published: the crate is being built by the OpenSpec change `add-wal`
(`openspec/changes/add-wal/`), whose `design.md` holds its contract.
