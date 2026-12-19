# Local patch to nice-plug 0.4.2

Upstream: nice-plug on crates.io (a nih-plug fork), ISC licence.

## Change
`src/wrapper/vst3.rs`: `Vst3Plugin::vst3_host_context(&mut self, context)`, a default no-op method.
`src/wrapper/vst3/wrapper.rs` (`IPluginBase::initialize`): calls it with the host context the host passed in,
instead of dropping it.

## Why
Polish Pitch lists the clips on its own REAPER track. REAPER offers its API to VST3 plugins through
`IReaperHostApplication`, queried from that host context (reaper_vst3_interfaces.h); nice-plug threw the context
away. The CLAP side needs no patch: Pitch exports its own CLAP entry (`plugins/pitch/src/reaper.rs`).

Drop this patch if upstream nice-plug exposes the host context.
