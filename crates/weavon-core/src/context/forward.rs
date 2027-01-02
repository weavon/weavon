//! The methods of [`Host`](super::Host) that a wrapper passes on to another host.

/// Adds each named method of `Host` with a call of the same method of `$to`.
///
/// A wrapper names its methods, because a new method of `Host` can need a
/// check of the wrapper first.
#[doc(hidden)]
#[macro_export]
macro_rules! forward_host {
    ($self:ident => $to:expr; $($name:ident)+) => {
        $($crate::forward_host! { @$name $self $to })+
    };
    (@fn $self:ident $to:expr; mut $name:ident($($arg:ident: $type:ty),*) $(-> $out:ty)?) => {
        fn $name(&mut $self, $($arg: $type),*) $(-> $out)? {
            $to.$name($($arg),*)
        }
    };
    (@fn $self:ident $to:expr; $name:ident() -> $out:ty) => {
        fn $name(&$self) -> $out {
            $to.$name()
        }
    };
    (@is_sandboxed $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; is_sandboxed() -> bool } };
    (@uses_real_files $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; uses_real_files() -> bool } };
    (@read_file $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut read_file(path: &str) -> ::std::io::Result<Vec<u8>> } };
    (@read_file_limited $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut read_file_limited(path: &str, max_bytes: usize) -> ::std::io::Result<Vec<u8>> } };
    (@read_font $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut read_font(path: &str, max_bytes: usize) -> ::std::io::Result<Vec<u8>> } };
    (@read_regular_file $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut read_regular_file(path: &str, max_bytes: Option<usize>) -> ::std::io::Result<Vec<u8>> } };
    (@open_regular_file $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut open_regular_file(path: &str, max_bytes: u64) -> ::std::io::Result<Box<dyn $crate::byte_source::ByteSource>> } };
    (@file_exists $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut file_exists(path: &str) -> bool } };
    (@write_file $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut write_file(path: &str, contents: &[u8]) -> ::std::io::Result<()> } };
    (@write_media_file $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut write_media_file(root_dir: &str, rel_path: &str, contents: &[u8]) -> ::std::io::Result<()> } };
    (@fetch_url $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut fetch_url(url: &str, headers: &[($crate::Text, $crate::Text)]) -> $crate::Result<(Vec<u8>, Option<$crate::Text>)> } };
    (@supports_single_hop_fetch $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; supports_single_hop_fetch() -> bool } };
    (@fetch $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut fetch(request: &$crate::FetchRequest<'_>) -> $crate::Result<$crate::FetchResponse> } };
    (@fetch_with_idle $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut fetch_with_idle(request: &$crate::FetchRequest<'_>, idle_timeout: Option<::std::time::Duration>) -> $crate::Result<$crate::FetchResponse> } };
    (@fetch_stream $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut fetch_stream(request: &$crate::FetchRequest<'_>) -> $crate::Result<($crate::FetchResponse, Box<dyn ::std::io::Read>)> } };
    (@current_time $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut current_time() -> $crate::Timestamp } };
    (@random_bytes $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut random_bytes(count: usize) -> Vec<u8> } };
    (@environment_variable $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut environment_variable(name: &str) -> Option<$crate::Text> } };
    (@show_log_message $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut show_log_message(message: &$crate::LogMessage) } };
    (@show_process_stderr $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut show_process_stderr(bytes: &[u8]) } };
    (@write_standard_stream $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut write_standard_stream(stream: $crate::StandardStream, bytes: &[u8]) } };
    (@list_directory $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut list_directory(path: &str) -> ::std::io::Result<Vec<$crate::Text>> } };
    (@create_directory $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut create_directory(path: &str, parents: bool) -> ::std::io::Result<()> } };
    (@remove_file $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut remove_file(path: &str) -> ::std::io::Result<()> } };
    (@remove_directory $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut remove_directory(path: &str, recursive: bool) -> ::std::io::Result<()> } };
    (@rename $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut rename(from: &str, to: &str) -> ::std::io::Result<()> } };
    (@copy_file $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut copy_file(from: &str, to: &str) -> ::std::io::Result<()> } };
    (@path_kind $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut path_kind(path: &str, follow_links: bool) -> ::std::io::Result<$crate::PathKind> } };
    (@is_regular_file $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut is_regular_file(path: &str) -> ::std::io::Result<bool> } };
    (@path_times $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut path_times(path: &str) -> ::std::io::Result<$crate::PathTimes> } };
    (@canonical_path $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut canonical_path(path: &str) -> ::std::io::Result<$crate::Text> } };
    (@read_link $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut read_link(path: &str) -> ::std::io::Result<$crate::Text> } };
    (@entry_access $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut entry_access(paths: &[&str]) -> ::std::io::Result<Vec<$crate::EntryAccess>> } };
    (@accounts $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut accounts() -> ::std::io::Result<$crate::Accounts> } };
    (@user_id $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut user_id() -> ::std::io::Result<u32> } };
    (@working_directory $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut working_directory() -> ::std::io::Result<$crate::Text> } };
    (@set_working_directory $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut set_working_directory(path: &str) -> ::std::io::Result<()> } };
    (@environment $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut environment() -> ::std::io::Result<Vec<($crate::Text, $crate::Text)>> } };
    (@set_environment_variable $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut set_environment_variable(name: &str, value: Option<&str>) -> ::std::io::Result<()> } };
    (@run_process $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut run_process(program: &str, arguments: &[$crate::Text], input: &[u8]) -> ::std::io::Result<$crate::ProcessOutput> } };
    (@run_process_with $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut run_process_with(request: &$crate::ProcessRequest<'_>) -> ::std::io::Result<$crate::ProcessOutput> } };
    (@run_process_until $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut run_process_until(request: &$crate::ProcessRequest<'_>, deadline: Option<::std::time::Instant>, cancel: Option<&$crate::CancelToken>) -> ::std::io::Result<$crate::ProcessOutput> } };
    (@run_process_with_idle $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut run_process_with_idle(request: &$crate::ProcessRequest<'_>, idle_timeout: Option<::std::time::Duration>) -> ::std::io::Result<$crate::ProcessOutput> } };
    (@create_temporary_directory $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut create_temporary_directory(parent: &str, template: &str) -> ::std::io::Result<$crate::Text> } };
    (@processor_time $self:ident $to:expr) => { $crate::forward_host! { @fn $self $to; mut processor_time() -> ::std::io::Result<::std::time::Duration> } };
}
