# Proposal: Linux addresses the ALSA MIDI device by name (`sendmidi`)

## Why

On Linux the upload transport is pinned to `amidi` whenever `amidi` exists, so a machine
with both tools installed can never address the ALSA MIDI device by name:

- `detect_upload_transport` (`src/app.rs:727-746`) runs `amidi -l` whenever `amidi` is on
  `PATH` and only runs `sendmidi list` when `amidi` is absent.
- `probe_upload_transport` (`src/app.rs:680-684`) prefers the `amidi` output when both are
  supplied.
- `send_command` (`src/app.rs:559-571`) and `transport_line` (`src/app.rs:574-612`) both
  key on `self.amidi`, so the `sendmidi` branch is unreachable while `amidi` is present.

The two tools do not share a port vocabulary (`openspec/specs/midi-upload/spec.md`: an
`amidi` port is a rawmidi token `hw:1,0`, a `sendmidi` port is a device name). Only
`sendmidi` addresses the device through the ALSA sequencer by name, which is the path that
still works when the rawmidi node is claimed by another client or is virtual; `amidi`
opens the raw device.

Request, verbatim: *"use midisend to address alsa midi device"*. Resolved name: `sendmidi`
(`sendmidi dev <name> syf <file>`, `docs/uploading.md`). The program literally called
`midisend` is a different tool — MidiSend 0.0.1 from AlsaModularSynth
(`midisend --alsa <client:port> --note|--control|--program|--bend|--off`, one channel event
per run) — and it has no SysEx event type, so it cannot carry the DROID patch upload.

## What Changes

- Discovery runs `sendmidi list` when `sendmidi` is on `PATH`; `amidi -l` becomes the
  fallback when `sendmidi` is absent.
- `send_command` returns `sendmidi dev <port> syf <file>` whenever `sendmidi` listed the
  ports, and `amidi -p <port> -s <file>` only when `amidi` is the tool in use.
- `transport_line` names the tool that carries the send with the matching port kind
  (`DROID MIDI device <name> via sendmidi` versus `USB-MIDI hw:1,0 via amidi`).
- `missing_reasons` keeps naming the listing command that actually ran or would run.
- The modal, the confirm flow, the background send, the staged payload file and the
  reaping stay exactly as they are.
- `docs/uploading.md` and `docs/platforms.md` state the new discovery order and tool
  preference; `ARCHITECTURE.md` is regenerated with the repo's `/make-architecture` target.

## Capabilities

### Modified Capabilities

- `midi-upload`: port discovery now prefers `sendmidi list` and falls back to `amidi -l`,
  inverting the previous Linux rule; the modal and status keep naming the tool in use.

## Impact

- Changed: `src/app.rs` (`UploadTransport`, `probe_upload_transport`,
  `detect_upload_transport`, their unit tests), `src/gui/overlays.rs` (modal specs and
  tests that pin `amidi`), `src/handler.rs` (upload-handler tests), `docs/uploading.md`,
  `docs/platforms.md`, `ARCHITECTURE.md` (generated).
- No new dependency, no `Cargo.lock` change, no new config key, no new type: the existing
  `UploadTransport.amidi` / `UploadTransport.sendmidi` booleans stay the single source of
  the choice.
- macOS and Windows are unaffected: neither has `amidi`, so `sendmidi` was already the
  only path there.
- Linux machines with both tools installed switch to `sendmidi`; the confirm modal names
  the tool, so the change is visible where the send is confirmed.

## Non-goals

- Integrating the program called `midisend` (MidiSend 0.0.1): it sends single channel
  events over the ALSA sequencer and has no SysEx event type, so it cannot carry the
  framed patch payload, and adding a channel-event sender is a separate capability.
- `aseqsend`: it addresses an ALSA sequencer port (`client:port`) but requires a Standard
  MIDI File, not the in-memory framed buffer.
- A configurable transport key in `config.toml`: the request names one tool; a user-facing
  selector is speculative surface until someone asks for it.
- A native MIDI crate (`midir`): the archived `cross-platform-builds` change keeps the
  external-tool bridge and adds no dependency.
- Any change to payload framing, the confirm modal's shape, the background send, or the
  help text.
