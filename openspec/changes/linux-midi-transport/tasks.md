# Tasks: linux-midi-transport

Wave plan: `[1.1]` -> `[1.2]` -> `[2.1]` -> `[2.2]`. Tasks sharing `src/app.rs` run
sequentially even where `depends_on` is empty.

## 1. Transport preference

- [x] 1.1 Flip the Linux transport preference in `src/app.rs`: `detect_upload_transport` runs `sendmidi list` when `sendmidi` is on `PATH` and `amidi -l` only when it is absent; `probe_upload_transport` prefers the `sendmidi` output when both are supplied; `send_command` and `transport_line` check `self.sendmidi` first, keeping the `amidi` branch for an `amidi`-only machine; `missing_reasons` names the listing command that actually ran. Verify with unit tests: both tools present and `sendmidi list` naming a DROID device yields the `sendmidi` command and modal line, an `amidi`-only fixture still yields `amidi -p hw:X -s` and `via amidi`, and the absent-port message names `sendmidi list` versus `amidi -l` per tool set. <!-- agent: rusty-engineer.build, depends_on: [], touches: [src/app.rs] -->
- [x] 1.2 Update the pinned `amidi`-first expectations to the new order: the probe/send transport tests in `src/app.rs` (around the existing `upload_test_transport` / `probe_transport_line_describes_usb_and_din` / `send_command_follows_the_tool_that_listed_the_ports` cases), the modal specs and lines in `src/gui/overlays.rs` (`upload_good_transport`, the transport-line assertions), and the upload-handler fixture in `src/handler.rs` (`blocked_transport`). Verify with `cargo test --locked` and confirm an `amidi`-only transport is still covered so the fallback cannot rot. <!-- agent: rusty-engineer.fast, depends_on: [1.1], touches: [src/app.rs, src/gui/overlays.rs, src/handler.rs] -->

## 2. Documentation

- [ ] 2.1 Update `docs/uploading.md` and `docs/platforms.md`: the discovery order now lists `sendmidi list` first with `amidi -l` as the fallback on Linux, the prerequisites matrix names both tools for Linux, and the port-vocabulary paragraph and its example modal lines (`via sendmidi` / `via amidi`) match the code. Verify that no page still says `amidi` wins when both exist and that every tool name and command string matches `src/app.rs`. <!-- agent: fullstack-engineer.fast, depends_on: [1.2], touches: [docs/uploading.md, docs/platforms.md] -->
- [ ] 2.2 Regenerate `ARCHITECTURE.md` with the repo's `/make-architecture` target so the MIDI transport section records the `sendmidi`-first Linux discovery order and the `amidi` fallback. Verify the regenerated file contains no stale "`amidi` wins when both exist" claim and that the generated file matches the template output. <!-- agent: fullstack-engineer.fast, depends_on: [2.1], touches: [ARCHITECTURE.md] -->

**Total: 4 tasks**
**Agent assignments**: rusty-engineer (1.1, 1.2), fullstack-engineer (2.1, 2.2)
