/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The binary protocol's bytes: the 256-byte header, XXH3-64 checksums and chunk tables, the commands, and every
//! body's layout with its view and builder. No I/O.
//!
//! A frame is read in the order the protocol checks it: [`HeaderView::new`] takes the header's 256 bytes (the
//! length), [`HeaderView::verify`] checks its checksum, command, reserved bytes, cluster and size, and
//! [`FrameView::validate`] does both and then checks the body's chunk table and chunks. A frame is built with
//! [`Header::encode_frame`], which appends the chunk table and fills in `size` and the checksums.
//!
//! A body is read through its command's view, a [`BodyView`] constructed from the validated frame, which checks the
//! command header's fields and the body's structure once: a section table of u32 offsets and lengths, sections
//! aligned to 8 bytes, counts, UTF-8 text and terms; every value is then read in place. A body is built from its
//! owned type, a [`BodyBuilder`], whose [`BodyBuilder::frame`] gives the frame. Terms a client sends are RDF terms by
//! their text, in a request's term table (`PROTOCOL.md` §4.4); terms a server returns are `ultragraphdb_core_terms`'
//! encodings, in a result batch's term table.
//!
//! The crate is data plane (Ultra rule 3): every frame of a connection and of the log passes through it. A view
//! borrows the receive buffer and copies no value out of it. What it allocates is bounded by its frame, at most
//! [`MAX_FRAME_SIZE`]: the index a view builds while it checks a term table, a body's args or its change records, and
//! the frame a builder returns.

// Arithmetic on decoded wire input is checked: an overflow here would be a malformed input
// accepted with a wrapped value, so it is refused instead (user decision 2026-11-12; the lint is not in the
// workspace table because elsewhere it flags provably bounded index math).
#![deny(clippy::arithmetic_side_effects)]

mod errors;
mod traits;
mod types;
mod utils;

pub use crate::errors::statement_error::{StatementError, StatementErrorEnum};
pub use crate::traits::body_builder::BodyBuilder;
pub use crate::traits::body_view::BodyView;
pub use crate::types::abort::Abort;
pub use crate::types::abort_view::AbortView;
pub use crate::types::action::Action;
pub use crate::types::authenticate::Authenticate;
pub use crate::types::authenticate_view::AuthenticateView;
pub use crate::types::begin::Begin;
pub use crate::types::begin_view::BeginView;
pub use crate::types::bind::Bind;
pub use crate::types::bind_kind::BindKind;
pub use crate::types::bind_view::BindView;
pub use crate::types::bucket_range::BucketRange;
pub use crate::types::build_outcome::BuildOutcome;
pub use crate::types::cancel::Cancel;
pub use crate::types::cancel_view::CancelView;
pub use crate::types::catalog::Catalog;
pub use crate::types::catalog_announcement::CatalogAnnouncement;
pub use crate::types::catalog_frames::CatalogFrames;
pub use crate::types::catalog_view::CatalogView;
pub use crate::types::challenge::Challenge;
pub use crate::types::challenge_view::ChallengeView;
pub use crate::types::check::Check;
pub use crate::types::check_kind::CheckKind;
pub use crate::types::check_outcome::CheckOutcome;
pub use crate::types::check_view::CheckView;
pub use crate::types::chunk_layout::ChunkLayout;
pub use crate::types::chunked_body::ChunkedBody;
pub use crate::types::close_request::CloseRequest;
pub use crate::types::close_request_view::CloseRequestView;
pub use crate::types::closed::Closed;
pub use crate::types::closed_partition::ClosedPartition;
pub use crate::types::closed_view::ClosedView;
pub use crate::types::column_type::ColumnType;
pub use crate::types::command::Command;
pub use crate::types::commit::Commit;
pub use crate::types::commit_operation::CommitOperation;
pub use crate::types::commit_view::CommitView;
pub use crate::types::compute_node::ComputeNode;
pub use crate::types::conditional_write::ConditionalWrite;
pub use crate::types::conditional_write_view::ConditionalWriteView;
pub use crate::types::conflict_kind::ConflictKind;
pub use crate::types::credit::Credit;
pub use crate::types::credit_view::CreditView;
pub use crate::types::decision::Decision;
pub use crate::types::declare::Declare;
pub use crate::types::declare_view::DeclareView;
pub use crate::types::declared::Declared;
pub use crate::types::declared_entity_type::DeclaredEntityType;
pub use crate::types::declared_kind::DeclaredKind;
pub use crate::types::declared_predicate::DeclaredPredicate;
pub use crate::types::declared_relation::DeclaredRelation;
pub use crate::types::default_entry::DefaultEntry;
pub use crate::types::default_entry_view::DefaultEntryView;
pub use crate::types::defaults::Defaults;
pub use crate::types::defaults_frames::DefaultsFrames;
pub use crate::types::defaults_view::DefaultsView;
pub use crate::types::describe::Describe;
pub use crate::types::describe_entry::DescribeEntry;
pub use crate::types::describe_entry_view::DescribeEntryView;
pub use crate::types::describe_frames::DescribeFrames;
pub use crate::types::describe_view::DescribeView;
pub use crate::types::direct_write::DirectWrite;
pub use crate::types::direct_write_view::DirectWriteView;
pub use crate::types::direction::Direction;
pub use crate::types::drop_command::DropCommand;
pub use crate::types::drop_command_view::DropCommandView;
pub use crate::types::drop_kind::DropKind;
pub use crate::types::ended::Ended;
pub use crate::types::ended_view::EndedView;
pub use crate::types::entries::Entries;
pub use crate::types::entries_end::EntriesEnd;
pub use crate::types::entries_sequence::EntriesSequence;
pub use crate::types::entries_view::EntriesView;
pub use crate::types::entry_kind::EntryKind;
pub use crate::types::epoch_close::EpochClose;
pub use crate::types::epoch_close_view::EpochCloseView;
pub use crate::types::error_code::ErrorCode;
pub use crate::types::error_reply::ErrorReply;
pub use crate::types::error_reply_view::ErrorReplyView;
pub use crate::types::execute::Execute;
pub use crate::types::execute_view::ExecuteView;
pub use crate::types::frame_view::FrameView;
pub use crate::types::header::Header;
pub use crate::types::header_view::HeaderView;
pub use crate::types::held::Held;
pub use crate::types::held_view::HeldView;
pub use crate::types::hello::Hello;
pub use crate::types::hello_view::HelloView;
pub use crate::types::install::Install;
pub use crate::types::install_view::InstallView;
pub use crate::types::join::Join;
pub use crate::types::join_view::JoinView;
pub use crate::types::key_values::KeyValues;
pub use crate::types::language::Language;
pub use crate::types::lease::Lease;
pub use crate::types::lease_view::LeaseView;
pub use crate::types::link::Link;
pub use crate::types::member::Member;
pub use crate::types::members::Members;
pub use crate::types::members_view::MembersView;
pub use crate::types::migrate::Migrate;
pub use crate::types::migrate_action::MigrateAction;
pub use crate::types::migrate_state::MigrateState;
pub use crate::types::migrate_view::MigrateView;
pub use crate::types::monotonic::Monotonic;
pub use crate::types::node_list::NodeList;
pub use crate::types::node_state::NodeState;
pub use crate::types::nodes::Nodes;
pub use crate::types::nodes_view::NodesView;
pub use crate::types::object_record::ObjectRecord;
pub use crate::types::object_records::ObjectRecords;
pub use crate::types::object_records_builder::ObjectRecordsBuilder;
pub use crate::types::operation::Operation;
pub use crate::types::operation_result::OperationResult;
pub use crate::types::operation_view::OperationView;
pub use crate::types::pattern_slot::PatternSlot;
pub use crate::types::placement::Placement;
pub use crate::types::placement_view::PlacementView;
pub use crate::types::preferred_leader::PreferredLeader;
pub use crate::types::prepare::Prepare;
pub use crate::types::prepare_view::PrepareView;
pub use crate::types::purge::Purge;
pub use crate::types::purge_view::PurgeView;
pub use crate::types::quad_pattern::QuadPattern;
pub use crate::types::query::Query;
pub use crate::types::query_view::QueryView;
pub use crate::types::read::Read;
pub use crate::types::read_level::ReadLevel;
pub use crate::types::read_view::ReadView;
pub use crate::types::recall::Recall;
pub use crate::types::recall_view::RecallView;
pub use crate::types::record_entry::RecordEntry;
pub use crate::types::record_kind::RecordKind;
pub use crate::types::record_operation::RecordOperation;
pub use crate::types::record_registration::RecordRegistration;
pub use crate::types::reference::Reference;
pub use crate::types::reference_mode::ReferenceMode;
pub use crate::types::reference_registration::ReferenceRegistration;
pub use crate::types::reference_status::ReferenceStatus;
pub use crate::types::reference_view::ReferenceView;
pub use crate::types::refused_request::RefusedRequest;
pub use crate::types::register::Register;
pub use crate::types::register_view::RegisterView;
pub use crate::types::report::Report;
pub use crate::types::report_kind::ReportKind;
pub use crate::types::report_view::ReportView;
pub use crate::types::request_term::RequestTerm;
pub use crate::types::request_term_view::RequestTermView;
pub use crate::types::result_batch::ResultBatch;
pub use crate::types::result_term::ResultTerm;
pub use crate::types::result_term_view::ResultTermView;
pub use crate::types::result_view::ResultView;
pub use crate::types::resume_key::ResumeKey;
pub use crate::types::resume_key_view::ResumeKeyView;
pub use crate::types::resume_row::ResumeRow;
pub use crate::types::retired_fate::RetiredFate;
pub use crate::types::retired_item::RetiredItem;
pub use crate::types::retired_name::RetiredName;
pub use crate::types::retired_name_view::RetiredNameView;
pub use crate::types::role_kind::RoleKind;
pub use crate::types::roster::Roster;
pub use crate::types::roster_view::RosterView;
pub use crate::types::round_body::RoundBody;
pub use crate::types::round_header::RoundHeader;
pub use crate::types::round_view::RoundView;
pub use crate::types::runs_again::RunsAgain;
pub use crate::types::scan::Scan;
pub use crate::types::scan_at::ScanAt;
pub use crate::types::scan_range::ScanRange;
pub use crate::types::scan_view::ScanView;
pub use crate::types::session::Session;
pub use crate::types::session_check::SessionCheck;
pub use crate::types::session_view::SessionView;
pub use crate::types::statement_cache::StatementCache;
pub use crate::types::statement_target::StatementTarget;
pub use crate::types::subscribe::Subscribe;
pub use crate::types::subscribe_view::SubscribeView;
pub use crate::types::tenant_run::TenantRun;
pub use crate::types::term_table::TermTable;
pub use crate::types::term_table_view::TermTableView;
pub use crate::types::verify::Verify;
pub use crate::types::verify_view::VerifyView;
pub use crate::types::warning::Warning;
pub use crate::types::warning_view::WarningView;
pub use crate::types::warnings::Warnings;
pub use crate::types::welcome::Welcome;
pub use crate::types::welcome_view::WelcomeView;
pub use crate::types::write::Write;
pub use crate::types::write_change::WriteChange;
pub use crate::types::write_set_record::{OwnedEntry, WriteSetRecord};
pub use crate::types::write_set_record_view::WriteSetRecordView;
pub use crate::types::write_view::WriteView;
pub use crate::utils::checksum::{xxh3_64, xxh3_64_with_seed};
pub use crate::utils::constants::{
    ABSENT, CATALOG_BYTES_MAX, CHUNK_SIZE, COMMAND_HEADER_SIZE, DEFAULT_INITIAL_CREDIT,
    DEFAULT_MAX_STREAMS, DEFAULT_MAX_WRITE_SET, DEFAULT_TRANSACTION_MS, DESCRIBE_ENTRY_SIZE,
    DETAIL_TRANSACTION_NOT_HELD, DETAIL_VALUE_CUT, FIRST_CHUNK_SIZE, FLAG_LAST, HEADER_SIZE,
    LEAF_SIZE, MAX_EPOCH, MAX_FRAME_FLOOR, MAX_FRAME_FLOOR_U32, MAX_FRAME_SIZE, MAX_FRAME_SIZE_U32,
    MAX_TERM_DEPTH, NODE_TAGS_MAX, NODES_MAX, OPERATION_RESULT_SIZE, PATTERN_COLUMNS_MAX,
    PROTOCOL_VERSION, PURGE_IRIS_MAX, QUERY_COLUMNS_MAX, QUERY_TEXT_RESERVE, RECORD_FIXED_SIZE,
    RECORD_OPERATION_SIZE, RECORD_REGISTRATION_SIZE, RECORD_SECTIONS, REPLICA_COMMANDS,
    RETIRED_COMMANDS, RETIRED_NAME_SIZE, ROLE_COMMANDS, ROLE_MAX_STREAMS, SCAN_RANGE_SIZE,
    SOURCE_NAME_MAX, TAGS_MAX, WARNING_MESSAGE_MAX, WARNING_SIZE, WARNINGS_MAX,
};
pub use crate::utils::node_text::{is_advertised_address, is_tag};
