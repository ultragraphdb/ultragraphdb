/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_error_protocol::ProtocolError;

use crate::utils::constants::ROLE_COMMANDS;

/// What a frame's body is: the header's `command`, a closed registry of the protocol's commands.
///
/// A command's number is never reused for another meaning. Retiring a command removes its variant and adds its
/// number to [`crate::RETIRED_COMMANDS`], where it stays; a frame carrying it is then refused as an unknown command.
/// Number 0 is never assigned, so a zeroed header names no command, and [`crate::REPLICA_COMMANDS`] is reserved for
/// stage 8's replica commands. [`crate::ROLE_COMMANDS`] holds the role commands, which roles exchange and a client
/// never sends or receives (`PROTOCOL.md` §3, §13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Command {
    /// A client opens a connection: its protocol range and release.
    Hello,
    /// The server's answer to Hello: the chosen protocol and its limits.
    Welcome,
    /// A session is registered.
    Register,
    /// A transaction begins on a stream.
    Begin,
    /// A transaction commits, with its session and request number.
    Commit,
    /// A transaction aborts.
    Abort,
    /// A data request: a quad pattern, a limit and a resume key.
    Read,
    /// A changeset.
    Write,
    /// A commit-time operation.
    Operation,
    /// A statement is prepared.
    Prepare,
    /// A prepared statement is executed with its parameters.
    Execute,
    /// The data dictionary's answer.
    Describe,
    /// A columnar result batch.
    Result,
    /// More credit for a result stream.
    Credit,
    /// A stream is cancelled.
    Cancel,
    /// An error: a code, the stream and a message.
    Error,
    /// The log record of a round.
    Round,
    /// One message of a SASL exchange on stream 0.
    Authenticate,
    /// A predicate, a graph, a tenant's data or everything in a tenant dropped.
    Drop,
    /// A changeset committed as one transaction in one frame.
    DirectWrite,
    /// Commit-time operations, with any changes, committed as one transaction in one frame.
    ConditionalWrite,
    /// A query of the GQL core or the SPARQL core, in the transaction it names.
    Query,
    /// The sources of a tenant's schema, installed as a catalog version.
    Install,
    /// 24: the legal purge of the instances a list of IRIs names (`PROTOCOL.md` §8.5).
    Purge,
    /// 25: one action of a migration's run (`PROTOCOL.md` §8.6).
    Migrate,
    /// 27: the cluster's compute nodes, sent unasked on stream 0 to an authenticated client (`PROTOCOL.md` §5.4).
    Nodes,
    /// Role command 512: a storage or compute process registers with the system group: its kind, role address and
    /// partitions.
    Join,
    /// Role command 513: the roles that joined: each storage partition's process address and each compute process's.
    Members,
    /// Role command 514: storage asks for the sequencer's epoch closes, from the last it holds.
    Subscribe,
    /// Role command 515: one of the sequencer's closes: its epoch, time, catalog announcements and session evictions.
    EpochClose,
    /// Role command 516: a partition leases a block of sequences of one type.
    Lease,
    /// Role command 517: the placement map in effect at an epoch.
    Placement,
    /// Role command 518: a tenant's catalog version, its bytes opaque.
    Catalog,
    /// Role command 519: the first half of verifying a principal's SCRAM proof: its salt and iteration count.
    Challenge,
    /// Role command 520: the second half: the proof checked against the principal's stored key.
    Verify,
    /// Role command 521: compute binds a read-write transaction, or a Drop, to a partition on a stream of its own.
    Bind,
    /// Role command 522: compute asks a partition for a session's stored reply.
    Recall,
    /// Role command 524: storage's read kernel: key ranges of the partitions one process hosts, each at a version.
    Scan,
    /// Role command 525: a batch of one scanned range's entries, in key order.
    Entries,
    /// Role command 526: registrations of references at an entity's home, answered with the entity's ID and generation.
    Reference,
    /// Role command 527: a partition asks the sequencer to close its open epoch now.
    CloseRequest,
    /// Role command 528: compute asks the latest closed epoch of partitions a storage process hosts.
    Closed,
    /// Role command 529: a partition asks the metadata group to record an undeclared predicate's default entry.
    DefaultEntry,
    /// Role command 530: a partition reports a type change's check, or a failed index build, at a catalog version's epoch.
    Report,
    /// Role command 531: a partition holds a Write or an Operation sent on a Bind stream.
    Held,
    /// Role command 534: compute registers a session for a principal, answered with the same bytes.
    Session,
    /// Role command 535: the owner checks of one turn of an endpoint core, answered whole with every outcome filled.
    Check,
    /// Role command 536: the sessions whose requests in flight have ended; answered by nothing.
    Ended,
    /// Role command 538: compute asks for the catalog version a transaction's declarations or a Drop call for.
    Declare,
    /// Role command 537: a compute node reads the list of compute nodes from the system group (`PROTOCOL.md` §13.26).
    Roster,
    /// Role command 539: a tenant's default-entry predicates, continued across frames as a Catalog is.
    Defaults,
}

impl Command {
    /// Every command, in the order of its number.
    pub const ALL: [Command; 51] = [
        Command::Hello,
        Command::Welcome,
        Command::Register,
        Command::Begin,
        Command::Commit,
        Command::Abort,
        Command::Read,
        Command::Write,
        Command::Operation,
        Command::Prepare,
        Command::Execute,
        Command::Describe,
        Command::Result,
        Command::Credit,
        Command::Cancel,
        Command::Error,
        Command::Round,
        Command::Authenticate,
        Command::Drop,
        Command::DirectWrite,
        Command::ConditionalWrite,
        Command::Query,
        Command::Install,
        Command::Purge,
        Command::Migrate,
        Command::Nodes,
        Command::Join,
        Command::Members,
        Command::Subscribe,
        Command::EpochClose,
        Command::Lease,
        Command::Placement,
        Command::Catalog,
        Command::Challenge,
        Command::Verify,
        Command::Bind,
        Command::Recall,
        Command::Scan,
        Command::Entries,
        Command::Reference,
        Command::CloseRequest,
        Command::Closed,
        Command::DefaultEntry,
        Command::Report,
        Command::Held,
        Command::Session,
        Command::Check,
        Command::Ended,
        Command::Roster,
        Command::Declare,
        Command::Defaults,
    ];

    /// The command's number in the header.
    #[must_use]
    pub fn number(self) -> u16 {
        match self {
            Command::Hello => 1,
            Command::Welcome => 2,
            Command::Register => 3,
            Command::Begin => 4,
            Command::Commit => 5,
            Command::Abort => 6,
            Command::Read => 7,
            Command::Write => 8,
            Command::Operation => 9,
            Command::Prepare => 10,
            Command::Execute => 11,
            Command::Describe => 12,
            Command::Result => 13,
            Command::Credit => 14,
            Command::Cancel => 15,
            Command::Error => 16,
            Command::Round => 17,
            Command::Authenticate => 18,
            Command::Drop => 19,
            Command::DirectWrite => 20,
            Command::ConditionalWrite => 21,
            Command::Query => 22,
            Command::Install => 23,
            Command::Purge => 24,
            Command::Migrate => 25,
            Command::Nodes => 27,
            Command::Join => 512,
            Command::Members => 513,
            Command::Subscribe => 514,
            Command::EpochClose => 515,
            Command::Lease => 516,
            Command::Placement => 517,
            Command::Catalog => 518,
            Command::Challenge => 519,
            Command::Verify => 520,
            Command::Bind => 521,
            Command::Recall => 522,
            Command::Scan => 524,
            Command::Entries => 525,
            Command::Reference => 526,
            Command::CloseRequest => 527,
            Command::Closed => 528,
            Command::DefaultEntry => 529,
            Command::Report => 530,
            Command::Held => 531,
            Command::Session => 534,
            Command::Check => 535,
            Command::Ended => 536,
            Command::Roster => 537,
            Command::Declare => 538,
            Command::Defaults => 539,
        }
    }

    /// The command numbered `number`.
    ///
    /// # Errors
    ///
    /// [`ProtocolError::unknown_command`] when no command of this protocol has it: never assigned, retired, or
    /// reserved for the replica commands, retired (523), or first assigned at a later stage: 540 at stage 6.6
    /// (`PROTOCOL.md` §3).
    pub fn from_number(number: u16) -> Result<Command, ProtocolError> {
        match number {
            1 => Ok(Command::Hello),
            2 => Ok(Command::Welcome),
            3 => Ok(Command::Register),
            4 => Ok(Command::Begin),
            5 => Ok(Command::Commit),
            6 => Ok(Command::Abort),
            7 => Ok(Command::Read),
            8 => Ok(Command::Write),
            9 => Ok(Command::Operation),
            10 => Ok(Command::Prepare),
            11 => Ok(Command::Execute),
            12 => Ok(Command::Describe),
            13 => Ok(Command::Result),
            14 => Ok(Command::Credit),
            15 => Ok(Command::Cancel),
            16 => Ok(Command::Error),
            17 => Ok(Command::Round),
            18 => Ok(Command::Authenticate),
            19 => Ok(Command::Drop),
            20 => Ok(Command::DirectWrite),
            21 => Ok(Command::ConditionalWrite),
            22 => Ok(Command::Query),
            23 => Ok(Command::Install),
            24 => Ok(Command::Purge),
            25 => Ok(Command::Migrate),
            27 => Ok(Command::Nodes),
            512 => Ok(Command::Join),
            513 => Ok(Command::Members),
            514 => Ok(Command::Subscribe),
            515 => Ok(Command::EpochClose),
            516 => Ok(Command::Lease),
            517 => Ok(Command::Placement),
            518 => Ok(Command::Catalog),
            519 => Ok(Command::Challenge),
            520 => Ok(Command::Verify),
            521 => Ok(Command::Bind),
            522 => Ok(Command::Recall),
            524 => Ok(Command::Scan),
            525 => Ok(Command::Entries),
            526 => Ok(Command::Reference),
            527 => Ok(Command::CloseRequest),
            528 => Ok(Command::Closed),
            529 => Ok(Command::DefaultEntry),
            530 => Ok(Command::Report),
            531 => Ok(Command::Held),
            534 => Ok(Command::Session),
            535 => Ok(Command::Check),
            536 => Ok(Command::Ended),
            537 => Ok(Command::Roster),
            538 => Ok(Command::Declare),
            539 => Ok(Command::Defaults),
            _ => Err(ProtocolError::unknown_command(number)),
        }
    }

    /// Whether this is a role command, numbered in [`crate::ROLE_COMMANDS`]: one roles exchange on role connections,
    /// which a client endpoint refuses.
    #[must_use]
    pub fn is_role(self) -> bool {
        ROLE_COMMANDS.contains(&self.number())
    }

    /// The command as a client connection takes it. The client endpoint applies it to every request, and a client to
    /// every frame the server sends.
    ///
    /// # Errors
    ///
    /// [`ProtocolError::command_not_served`], naming its number, when it is a role command (`PROTOCOL.md` §2.5, step
    /// 3).
    pub fn on_client_connection(self) -> Result<Command, ProtocolError> {
        if self.is_role() {
            return Err(ProtocolError::command_not_served(self.number()));
        }
        Ok(self)
    }

    /// Whether `answer` is a command `PROTOCOL.md` §3 lists in this request's "Answered by": a Write's or an Operation's
    /// Held is its answer on a Bind stream, the one stream a role sends them on. An Error answers any request and is
    /// [`Command::answering`]'s to take.
    #[must_use]
    pub fn answered_by(self, answer: Command) -> bool {
        match self {
            Command::Hello => answer == Command::Welcome,
            Command::Commit | Command::DirectWrite | Command::ConditionalWrite => {
                answer == Command::Commit
            }
            Command::Read | Command::Execute | Command::Query => answer == Command::Result,
            Command::Write | Command::Operation => answer == Command::Held,
            Command::Subscribe => answer == Command::EpochClose,
            Command::Scan => answer == Command::Entries,
            Command::Recall => matches!(answer, Command::Commit | Command::Drop),
            Command::Register
            | Command::Begin
            | Command::Prepare
            | Command::Describe
            | Command::Authenticate
            | Command::Drop
            | Command::Install
            | Command::Purge
            | Command::Migrate
            | Command::Join
            | Command::Members
            | Command::Lease
            | Command::Placement
            | Command::Catalog
            | Command::Challenge
            | Command::Verify
            | Command::Bind
            | Command::Reference
            | Command::Closed
            | Command::DefaultEntry
            | Command::Report
            | Command::Session
            | Command::Check
            | Command::Declare
            | Command::Roster
            | Command::Defaults => answer == self,
            Command::Welcome
            | Command::Abort
            | Command::Result
            | Command::Credit
            | Command::Cancel
            | Command::Error
            | Command::Round
            | Command::EpochClose
            | Command::Entries
            | Command::CloseRequest
            | Command::Held
            | Command::Ended
            | Command::Nodes => false,
        }
    }

    /// The frame's command as the side that dialled takes it on the stream of `request`: an Error, or a command
    /// [`Command::answered_by`] lists.
    ///
    /// # Errors
    ///
    /// [`ProtocolError::command_not_served`], naming its number, for any other command (`PROTOCOL.md` §2.5, step 3).
    pub fn answering(self, request: Command) -> Result<Command, ProtocolError> {
        if self == Command::Error || request.answered_by(self) {
            return Ok(self);
        }
        Err(ProtocolError::command_not_served(self.number()))
    }

    /// Whether a frame of this command spends its stream's credit (`PROTOCOL.md` §11.3): a Result, an Entries, and the
    /// frames of a Describe's, a Catalog's or a Defaults' answer. A receiver, the side that dialled, refuses one past its stream's
    /// credit as [`ProtocolError::past_credit`].
    #[must_use]
    pub fn spends_credit(self) -> bool {
        matches!(
            self,
            Command::Result
                | Command::Entries
                | Command::Describe
                | Command::Catalog
                | Command::Defaults
        )
    }
}
