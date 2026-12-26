# MyLDRemote binary protocol, version 1

One WebSocket per viewed instance: `GET /ws/{instance_id}?ticket={ticket}`. Only binary frames. One message per WebSocket frame. All integers and floats are big-endian. A message with a wrong length, an unknown enum value, or a non-finite float is malformed: the server closes with code 1002.

`instance_id` is `ld9:0`, `ld14:1` and so on. The ticket comes from `POST /api/v1/ws-ticket`, is bound to the user and the instance, works once, and expires after 30 seconds.

## Handshake

1. The client sends Hello (0x15) within 5 seconds. Any other first message closes the socket with 1002.
2. The server answers ServerHello (0x06). If `result` is not 0 the server then closes with 1008.
3. Hello with mode 1 also asks for the lease. If it cannot be granted the connection stays open as a view and a Status gives the reason.
4. The server sends Config (0x01), an IDR (0x02), then live frames.

The server closes a socket that has sent nothing for 60 seconds. Clients send Ping every 5 seconds.

## Uplink (client to server)

| Code | Name | Layout after the code byte | Total bytes |
|---|---|---|---|
| 0x10 | Touch | act u8 (0 down, 1 move, 2 up, 3 cancel), pointer_id u16, x f32, y f32, pressure u16 | 14 |
| 0x11 | Scroll | reserved u8 = 0, x f32, y f32, dx i16, dy i16 (120 = one notch, positive dy = up, positive dx = right). No longer used: clients scroll with a finger that glides, and the server ignores this | 14 |
| 0x12 | Key | act u8 (0 down, 1 up), scancode u16 (Windows set 1; extended keys are 0xE0xx) | 4 |
| 0x13 | Text | len u16 (1 to 1024), UTF-8 bytes | 3 + len |
| 0x14 | Quality | preset u8, encoder u8 | 3 |
| 0x15 | Hello | proto u16 = 1, mode u8 (0 view, 1 control, 2 preview), preset u8, encoder u8, view_w u16, view_h u16 | 10 |
| 0x16 | KeyframeRequest | none | 1 |
| 0x17 | Ping | client_time u64 (opaque) | 9 |
| 0x18 | Lease | act u8 (0 request, 1 release) | 2 |
| 0x19 | Action | req_id u16, action u16 | 5 |
| 0x1A | Macro | act u8 (0 stop, 1 run), req_id u16, len u16 (0 to 255), UTF-8 file name | 6 + len |

`x` and `y` are 0.0 to 1.0 across the video picture; values outside are clamped. Presets: 0 saver (360p30), 1 standard (720p30), 2 smooth (720p60), 3 Full HD (1080p30), 4 Full HD smooth (1080p60). Encoders: 0 the host's setting (CPU unless an admin changed it), 1 CPU, 2 GPU; they count only while windows are captured (`window_capture`), since Android encodes by itself. Actions: 1 back, 2 home, 3 recent, 4 volume up, 5 volume down, 6 shake.

Several fingers work when ADB is enabled in the instance and the picture is not turned against the screen. Otherwise only the first finger counts.

Touch, Key, Text, Action and Quality need the control lease, and take it by themselves: a client whose user may operate the instance does not have to ask first. LEASE_GRANTED then comes as Status. A Touch or Key that does not begin a press never takes the lease. If somebody else is using the instance, or the user may only watch, the server answers Status (ActionResult for Action) with the reason, such as LEASE_HELD_BY_OTHER or FORBIDDEN. Admins may change Quality without the lease. Touches go straight to Android through ADB; without it a Touch that begins a press is answered with Status ACTION_UNSUPPORTED and does nothing. When a lease ends for any reason the server releases every pointer and key that is still down.

A preview is a small picture in a list: 360p30 unless somebody views the instance, it does not count as a viewer, and everything it sends except KeyframeRequest and Ping is ignored. MacroRun plays a macro once; `POST /instances/{id}/macros/run` can repeat it, also without an end. Everything the holder of the lease does still works meanwhile; their touches are extra fingers next to those of the macro. Status MACRO_RUNNING and MACRO_ENDED go to everybody who views the instance, and MACRO_RUNNING also to those who join meanwhile. Running a macro needs the operator role and an instance that nobody else is using, but no lease; every operator of the instance may stop it. Until it ends the instance counts as used by the person who started it. Starting a second macro on the instance is answered with MACRO_RUNNING. A macro does not end with the lease or the connection. Playing one counts as input, so a lease does not expire meanwhile. ActionResult and the Status of the same request can arrive in either order.

## Downlink (server to client)

13-byte header, then the payload: `type u8, pts_us u64, payload_len u32`. `pts_us` is 0 when the message is not a video frame.

| Code | Name | Payload |
|---|---|---|
| 0x01 | Config | width u16, height u16, fps u8, codec_len u8, codec ASCII (`avc1.42E01F`), then SPS and PPS as Annex-B |
| 0x02 | IDR | Annex-B access unit, always starting with SPS and PPS |
| 0x03 | P-frame | Annex-B access unit |
| 0x05 | Stats, once a second | fps_x10 u16, bitrate_kbps u32, dropped u32, encoder u8 (1 CPU, 2 GPU, 3 Android itself), viewers u8 |
| 0x06 | ServerHello | proto u16, result u16 (error code), lease u8 (1 = this client holds it), preset u8, encoder u8, width u16, height u16 |
| 0x07 | Status | code u16 (error code), arg u32 |
| 0x08 | Pong | client_time u64, unchanged |
| 0x0A | ActionResult | req_id u16, result u16 (error code) |

0x04 (clipboard) and 0x09 (keymap) are reserved; clients ignore downlink types they do not know.

A new Config may arrive at any time. The next video message after it is an IDR; the client reconfigures its decoder there. There are no B-frames, so decode order is display order.

## Congestion

Each client has its own bounded queue. When it is full, the server drops every video frame for that client until the next IDR. It never drops a single P-frame from the middle of a chain. Keyframe requests from all clients of one instance are merged to at most one IDR every 2 seconds.

## Status codes

Status, ServerHello and ActionResult use the numbers in `error-codes.json`. The `arg` of QUALITY_CHANGED is `preset << 8 | encoder mode`; the `arg` of MACRO_ENDED is 0 finished, 1 stopped or 2 failed; for other codes it is 0. LEASE_GRANTED and LEASE_LOST arrive as Status and are the only source of truth for the lease state in a client.
