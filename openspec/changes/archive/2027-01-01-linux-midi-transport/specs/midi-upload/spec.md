# midi-upload (delta)

## MODIFIED Requirements

### Requirement: Both transports, explicit failures

USB-MIDI (X7 autodetect) and DIN MIDI SHALL both be reachable on every supported platform; missing tools or hardware SHALL surface as a status error naming what is absent. Port discovery SHALL use `sendmidi list` where `sendmidi` exists and SHALL fall back to `amidi -l` when it does not, so a machine with both tools addresses the device by name. Tool detection SHALL resolve platform executable extensions, so `sendmidi.exe` on Windows counts as present. Because the two tools address ports differently (`hw:1,0` versus a device name), the confirm modal and the status SHALL name the tool that carries the send.

#### Scenario: Linux prefers sendmidi when both tools exist

- **WHEN** both `sendmidi` and `amidi` are on `PATH` and `sendmidi list` names a DROID device
- **THEN** the discovered ports are the `sendmidi` device names, the confirm modal names `sendmidi` as the transport, and the send command is `sendmidi dev <name> syf <file>`

#### Scenario: amidi-only Linux machine

- **WHEN** `sendmidi` is absent, `amidi` is present, and `amidi -l` lists a `hw:` port
- **THEN** the discovered ports are the `amidi` `hw:` tokens, the confirm modal names `amidi`, and the send command is `amidi -p <port> -s <file>`

#### Scenario: No hardware connected

- **WHEN** no DROID port is detected
- **THEN** the modal offers no `y` path and the status names the missing hardware or tool

#### Scenario: sendmidi-only machine

- **WHEN** `amidi` is absent, `sendmidi` is present, and `sendmidi list` names a DROID device
- **THEN** that device is offered as the USB-MIDI port and the modal names `sendmidi` as the transport

#### Scenario: Windows executable detection

- **WHEN** `sendmidi.exe` sits on `PATH` on Windows
- **THEN** the tool is reported present and a send can be offered
