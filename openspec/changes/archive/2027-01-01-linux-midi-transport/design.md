# Design: linux-midi-transport

## Context

The upload transport is one struct with two presence booleans and a port list:

- `UploadTransport { amidi, sendmidi, droid_port, other_ports }` (`src/app.rs:518-523`).
- `detect_upload_transport` (`src/app.rs:727-746`) probes `amidi -l` first and only runs
  `sendmidi list` when `amidi` is absent.
- `probe_upload_transport` (`src/app.rs:674-691`) is the pure seam; it prefers the `amidi`
  output when both are supplied.
- `send_command` (`src/app.rs:559-571`) and `transport_line` (`src/app.rs:574-612`) key on
  `self.amidi`.
- `can_send` (`:529-531`) and `missing_reasons` (`:535-552`) gate the modal and name the
  listing command that ran.

The 2026-10-19 `cross-platform-builds` change made the `amidi`-first order the rule for
Linux; the spec text (`openspec/specs/midi-upload/spec.md:38`) carries it.

## Decisions

### D1 — Prefer `sendmidi` when both tools are present

The probe and both formatters treat `sendmidi` as the preferred Linux transport and keep
`amidi` as the fallback. This reverses the cross-platform-builds rule.

Why: `sendmidi` addresses the ALSA MIDI device by its sequencer name, which also covers
a device whose rawmidi node is claimed or virtual; `amidi` needs the raw device
(`/dev/snd/midiC*`). The request names this path explicitly.

Cost: a Linux machine with both tools switches transport. The confirm modal and the status
bar name the tool (`… via sendmidi`), so the switch is visible where the send is
confirmed, and an `amidi`-only machine is unchanged.

### D2 — No new type, field or config key

`UploadTransport.amidi` / `.sendmidi` remain the source of the choice (`can_send` already
reads both). `send_command` and `transport_line` check `self.sendmidi` first and fall back
to the `amidi` branch. A `config.toml` selector would add user-facing surface with no
second consumer yet (YAGNI).

### D3 — The listing command that ran decides the vocabulary

`detect_upload_transport` runs `sendmidi list` when `sendmidi` exists and `amidi -l` when
it does not, and `probe_upload_transport` prefers the `sendmidi` output when both are
supplied. The two port vocabularies never mix: a `sendmidi` device name is never handed to
`amidi`, a `hw:` token never to `sendmidi`.

### D4 — `missing_reasons` follows the same order

The absent-port message keeps naming the command that actually ran, so a `sendmidi`-first
Linux machine says `sendmidi list` and an `amidi`-only machine says `amidi -l`.

### D5 — Rejected alternatives

| Candidate | Why rejected |
|---|---|
| `midisend` (MidiSend 0.0.1, AlsaModularSynth) | `--alsa <client:port>` plus one of `--note`, `--control`, `--program`, `--bend`, `--off`; no SysEx event type in its source, so it cannot carry the framed patch payload |
| `aseqsend` (alsa-utils) | Addresses a sequencer `client:port`, but reads a Standard MIDI File, not the in-memory framed buffer |
| native `midir` / ALSA crate | Archived `cross-platform-builds` keeps the external-tool bridge; the app links no MIDI library |
| `config.toml` transport selector | Adds surface for one requested tool; the modal already names the tool |

## Risks

- A Linux user with both tools sees the modal line change from `via amidi` to
  `via sendmidi`. Mitigation: the line is the documented place to look when the port is
  not the expected one (`docs/platforms.md`).
- `sendmidi list` may print a device without the DROID marker; the existing
  `parse_sendmidi_list` already keeps the entry as a DIN candidate.

## Tests

Pure seams keep this testable without hardware: `probe_upload_transport`,
`parse_sendmidi_list`, `parse_amidi_list`, `send_command`, `transport_line`,
`missing_reasons`, plus the modal spec in `src/gui/overlays.rs` and the handler test in
`src/handler.rs`. Every test runs off injected fixture strings; no test executes a tool.
