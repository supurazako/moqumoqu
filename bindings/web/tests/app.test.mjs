import test from "node:test";
import assert from "node:assert/strict";
import { MoqumoquClient } from "../dist/app.js";

function createFakeSession() {
  return {
    statusValue: "connected",
    messageListeners: new Set(),
    publishTrackCalls: [],
    subscribeCalls: [],
    unsubscribeCalls: [],
    publishCalls: [],
    publishBytesCalls: [],
    closed: false,
    onSubscribe: null,
    get status() {
      return this.statusValue;
    },
    async publishTrack(namespace, track) {
      this.publishTrackCalls.push([namespace, track]);
    },
    async subscribe(namespace, track) {
      this.subscribeCalls.push([namespace, track]);
      if (this.onSubscribe) {
        this.onSubscribe(namespace, track);
      }
    },
    async unsubscribe(namespace, track) {
      this.unsubscribeCalls.push([namespace, track]);
    },
    async publish(namespace, track, text) {
      this.publishCalls.push([namespace, track, text]);
    },
    async publishBytes(namespace, track, bytes) {
      this.publishBytesCalls.push([namespace, track, bytes]);
    },
    onMessage(listener) {
      this.messageListeners.add(listener);
      return () => {
        this.messageListeners.delete(listener);
      };
    },
    emit(namespace, track, text, groupId) {
      const message = { namespace, track, text };
      if (groupId !== undefined) {
        message.groupId = groupId;
      }
      for (const listener of [...this.messageListeners]) {
        listener(message);
      }
    },
    emitBytes(namespace, track, bytes, groupId) {
      const message = {
        namespace,
        track,
        text: new TextDecoder().decode(bytes),
        bytes,
      };
      if (groupId !== undefined) {
        message.groupId = groupId;
      }
      for (const listener of [...this.messageListeners]) {
        listener(message);
      }
    },
    onStatus(listener) {
      listener(this.statusValue);
      return () => {};
    },
    close() {
      this.closed = true;
      this.statusValue = "disconnected";
    },
  };
}

test("L0 channel buffers initial messages until the first listener", async () => {
  const session = createFakeSession();
  session.onSubscribe = (namespace, track) => {
    session.emit(namespace, track, "during-subscribe", 1n);
  };
  const client = new MoqumoquClient(session);
  const channel = await client.channel("chat");

  const received = [];
  channel.onMessage((message) => received.push(message));
  assert.deepEqual(received, [
    { channel: "chat", text: "during-subscribe", groupId: 1n },
  ]);

  session.emit("moqumoqu", "chat", "after-subscribe", 2n);
  assert.deepEqual(
    received.map((message) => message.text),
    ["during-subscribe", "after-subscribe"]
  );
});

test("L0 channel bounds the pre-listener buffer and stops buffering", async () => {
  const session = createFakeSession();
  const client = new MoqumoquClient(session);
  const channel = await client.channel("chat");

  for (let index = 0; index < 40; index++) {
    session.emit("moqumoqu", "chat", `m${index}`);
  }
  const first = [];
  const off = channel.onMessage((message) => first.push(message.text));
  assert.equal(first.length, 32);
  assert.equal(first[0], "m8");
  assert.equal(first[31], "m39");

  off();
  session.emit("moqumoqu", "chat", "missed");
  const second = [];
  channel.onMessage((message) => second.push(message.text));
  assert.deepEqual(second, []);

  session.emit("moqumoqu", "chat", "live");
  assert.deepEqual(second, ["live"]);
});

test("L0 channels close independently and release shared subscriptions on last close", async () => {
  const session = createFakeSession();
  const client = new MoqumoquClient(session);
  const alpha1 = await client.channel("alpha");
  const alpha2 = await client.channel("alpha");
  const beta = await client.channel("beta");
  assert.equal(session.messageListeners.size, 3);
  assert.equal(
    session.subscribeCalls.filter(([, track]) => track === "alpha").length,
    2
  );

  const got = { alpha1: [], alpha2: [], beta: [] };
  alpha1.onMessage((message) => got.alpha1.push(message.text));
  alpha2.onMessage((message) => got.alpha2.push(message.text));
  beta.onMessage((message) => got.beta.push(message.text));

  session.emit("moqumoqu", "alpha", "one");
  assert.deepEqual(got.alpha1, ["one"]);
  assert.deepEqual(got.alpha2, ["one"]);
  assert.deepEqual(got.beta, []);

  alpha1.close();
  assert.equal(session.messageListeners.size, 2);
  assert.equal(session.unsubscribeCalls.length, 0);
  assert.throws(() => alpha1.onMessage(() => {}), /closed/);
  await assert.rejects(alpha1.publish("nope"), /closed/);

  session.emit("moqumoqu", "alpha", "two");
  assert.deepEqual(got.alpha1, ["one"]);
  assert.deepEqual(got.alpha2, ["one", "two"]);

  alpha2.close();
  assert.deepEqual(session.unsubscribeCalls, [["moqumoqu", "alpha"]]);
  assert.equal(session.messageListeners.size, 1);

  session.emit("moqumoqu", "alpha", "three");
  session.emit("moqumoqu", "beta", "beta-one");
  assert.deepEqual(got.alpha2, ["one", "two"]);
  assert.deepEqual(got.beta, ["beta-one"]);

  alpha2.close();
  assert.equal(session.unsubscribeCalls.length, 1);

  const reopened = await client.channel("alpha");
  assert.equal(
    session.subscribeCalls.filter(([, track]) => track === "alpha").length,
    3
  );
  const gotReopened = [];
  reopened.onMessage((message) => gotReopened.push(message.text));
  session.emit("moqumoqu", "alpha", "four");
  assert.deepEqual(gotReopened, ["four"]);
  assert.deepEqual(got.alpha2, ["one", "two"]);

  client.close();
  assert.equal(session.closed, true);
  assert.equal(session.messageListeners.size, 0);
  assert.throws(() => reopened.onMessage(() => {}), /closed/);
  assert.throws(() => beta.onMessage(() => {}), /closed/);
});

test("L0 channel keeps text API and forwards raw binary payloads", async () => {
  const session = createFakeSession();
  const client = new MoqumoquClient(session);

  const publisher = await client.channel("video", { subscribe: false });
  const bytes = Uint8Array.of(0x00, 0x01, 0x80, 0xff);
  await publisher.publishBytes(bytes);
  await publisher.publish("text");
  assert.deepEqual(session.publishBytesCalls, [["moqumoqu", "video", bytes]]);
  assert.deepEqual(session.publishCalls, [["moqumoqu", "video", "text"]]);

  const viewer = await client.channel("video", { publish: false });
  await assert.rejects(viewer.publishBytes(bytes), /without publish/);
  const received = [];
  viewer.onMessage((message) => received.push(message));
  session.emitBytes("moqumoqu", "video", bytes, 9n);
  assert.equal(received.length, 1);
  assert.deepEqual(Array.from(received[0].bytes), Array.from(bytes));
  assert.equal(received[0].groupId, 9n);

  publisher.close();
  await assert.rejects(publisher.publishBytes(bytes), /closed/);
});

test("L0 failed channel open removes its listener and subscription ownership", async () => {
  const session = createFakeSession();
  let fail = true;
  session.onSubscribe = () => {
    if (fail) {
      throw new Error("subscribe failed");
    }
  };
  const client = new MoqumoquClient(session);

  await assert.rejects(
    client.channel("chat"),
    /could not open channel "chat": subscribe failed/
  );
  assert.equal(session.messageListeners.size, 0);
  assert.deepEqual(session.unsubscribeCalls, [["moqumoqu", "chat"]]);

  fail = false;
  const channel = await client.channel("chat");
  const got = [];
  channel.onMessage((message) => got.push(message.text));
  session.emit("moqumoqu", "chat", "ok");
  assert.deepEqual(got, ["ok"]);
  assert.equal(session.messageListeners.size, 1);
});
