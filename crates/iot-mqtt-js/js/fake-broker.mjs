// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// A minimal MQTT 3.1.1/5 broker and WebSocket server for tests, written independently of the
// Rust client. Everything stays on 127.0.0.1.

import { createHash } from "node:crypto";
import { createServer } from "node:http";

const varint = (n) => {
  const out = [];
  do {
    let byte = n % 128;
    n = Math.floor(n / 128);
    if (n > 0) byte |= 0x80;
    out.push(byte);
  } while (n > 0);
  return out;
};
const packet = (first, body) => Uint8Array.from([first, ...varint(body.length), ...body]);
const u16 = (n) => [n >> 8, n & 0xff];
const str = (s) => {
  const b = new TextEncoder().encode(s);
  return [...u16(b.length), ...b];
};

/** Answers client packets. `handle(bytes)` returns the replies. */
export function fakeBroker({ refuse = false } = {}) {
  let buffer = new Uint8Array();
  let version = 5;
  const received = [];
  const handle = (bytes) => {
    buffer = Uint8Array.from([...buffer, ...bytes]);
    const replies = [];
    for (;;) {
      if (buffer.length < 2) break;
      let length = 0, multiplier = 1, i = 1, byte;
      do {
        byte = buffer[i++];
        length += (byte & 0x7f) * multiplier;
        multiplier *= 128;
      } while (byte & 0x80 && i < buffer.length);
      if (buffer.length < i + length) break;
      const first = buffer[0];
      const body = buffer.slice(i, i + length);
      buffer = buffer.slice(i + length);
      const type = first >> 4;
      received.push(type);
      const v5 = version === 5;
      if (type === 1) { // CONNECT: protocol name, then the level (4 or 5).
        version = body[2 + ((body[0] << 8) | body[1])];
        const code = refuse ? (version === 5 ? 0x87 : 0x05) : 0;
        replies.push(version === 5 ? packet(0x20, [0, code, 0]) : packet(0x20, [0, code]));
      } else if (type === 8) { // SUBSCRIBE
        replies.push(packet(0x90, v5 ? [body[0], body[1], 0, 0x01] : [body[0], body[1], 0x01]));
      } else if (type === 10) { // UNSUBSCRIBE
        replies.push(packet(0xb0, v5 ? [body[0], body[1], 0, 0] : [body[0], body[1]]));
      } else if (type === 3) { // PUBLISH: ack QoS 1, then echo it back at QoS 0.
        const qos = (first >> 1) & 3;
        const topicLength = (body[0] << 8) | body[1];
        const topic = new TextDecoder().decode(body.slice(2, 2 + topicLength));
        let at = 2 + topicLength;
        if (qos > 0) {
          replies.push(packet(0x40, [body[at], body[at + 1]]));
          at += 2;
        }
        if (v5) {
          let propsLength = 0, m = 1, b;
          do { b = body[at++]; propsLength += (b & 0x7f) * m; m *= 128; } while (b & 0x80);
          at += propsLength;
        }
        const payload = body.slice(at);
        replies.push(packet(0x30, [...str(topic), ...(v5 ? [0] : []), ...payload]));
      } else if (type === 12) { // PINGREQ
        replies.push(packet(0xd0, []));
      }
    }
    return replies;
  };
  return { handle, received };
}

/** A WebSocket server (subprotocol "mqtt") in front of a fake broker. */
export async function webSocketBroker(options) {
  const broker = fakeBroker(options);
  const protocols = [];
  const server = createServer();
  server.on("upgrade", (req, socket) => {
    protocols.push(req.headers["sec-websocket-protocol"]);
    const accept = createHash("sha1")
      .update(req.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")
      .digest("base64");
    socket.write(
      "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
        `Sec-WebSocket-Accept: ${accept}\r\nSec-WebSocket-Protocol: mqtt\r\n\r\n`,
    );
    const send = (bytes) => {
      const header = bytes.length < 126 ? [0x82, bytes.length] : [0x82, 126, ...u16(bytes.length)];
      socket.write(Buffer.from([...header, ...bytes]));
    };
    let pending = Buffer.alloc(0);
    socket.on("data", (chunk) => {
      pending = Buffer.concat([pending, chunk]);
      while (pending.length >= 2) {
        const opcode = pending[0] & 0x0f;
        let length = pending[1] & 0x7f, at = 2;
        if (length === 126) { length = pending.readUInt16BE(2); at = 4; }
        if (pending.length < at + 4 + length) return;
        const mask = pending.slice(at, at + 4);
        const data = Buffer.from(pending.slice(at + 4, at + 4 + length).map((b, i) => b ^ mask[i % 4]));
        pending = pending.slice(at + 4 + length);
        if (opcode === 8) { socket.end(Buffer.from([0x88, 0])); return; }
        if (opcode === 2) for (const reply of broker.handle(data)) send(reply);
      }
    });
    socket.on("error", () => {});
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `ws://127.0.0.1:${server.address().port}/mqtt`,
    broker,
    protocols,
    close: () => { server.closeAllConnections?.(); server.close(); },
  };
}
