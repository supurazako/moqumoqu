import test from "node:test";
import assert from "node:assert/strict";
import { MoqtSession } from "../dist/webtransport.js";
import { encode_publish, encode_subscribe } from "../dist/wasm/moqumoqu_wasm.js";
import {
  encoder,
  FakeWebTransport,
  REQUEST_OK,
  deferred,
  installFakeTransports,
  makeBidiStream,
  requestError,
  subscribeOk,
  waitForWrites,
} from "./helpers.mjs";

async function connectFakeSession(t) {
  const transport = new FakeWebTransport();
  const installed = installFakeTransports(t);
  installed.enqueue(transport);
  const session = new MoqtSession({ url: "https://127.0.0.1:1/" });
  await session.connect();
  return { session, transport, installed };
}

test("publishTrack reserves unique aliases before awaiting stream creation", async (t) => {
  const { session, transport } = await connectFakeSession(t);
  const pending = [];
  transport.createBidirectionalStream = () => {
    const stream = deferred();
    pending.push(stream);
    return stream.promise;
  };

  const first = session.publishTrack("ns", "a");
  const second = session.publishTrack("ns", "b");
  assert.equal(pending.length, 2);

  const streamA = makeBidiStream();
  const streamB = makeBidiStream();
  pending[0].resolve(streamA.stream);
  pending[1].resolve(streamB.stream);
  await waitForWrites([streamA, streamB]);

  assert.deepEqual(
    streamA.writes[0],
    encode_publish(0n, encoder.encode("ns"), encoder.encode("a"), 0n)
  );
  assert.deepEqual(
    streamB.writes[0],
    encode_publish(2n, encoder.encode("ns"), encoder.encode("b"), 1n)
  );

  streamA.respond(REQUEST_OK);
  streamB.respond(REQUEST_OK);
  await Promise.all([first, second]);
});

test("publishTrack coalesces same-track requests and clears after failure", async (t) => {
  const { session, transport } = await connectFakeSession(t);
  const streams = [];
  transport.createBidirectionalStream = async () => {
    const stream = makeBidiStream();
    streams.push(stream);
    return stream.stream;
  };

  const first = session.publishTrack("ns", "same");
  const second = session.publishTrack("ns", "same");
  assert.equal(streams.length, 1);
  await waitForWrites([streams[0]]);
  assert.deepEqual(
    streams[0].writes[0],
    encode_publish(0n, encoder.encode("ns"), encoder.encode("same"), 0n)
  );
  streams[0].respond(REQUEST_OK);
  await Promise.all([first, second]);

  await session.publishTrack("ns", "same");
  assert.equal(streams.length, 1);

  const failed = [
    session.publishTrack("ns", "bad"),
    session.publishTrack("ns", "bad"),
  ];
  assert.equal(streams.length, 2);
  await waitForWrites([streams[1]]);
  const settled = Promise.allSettled(failed);
  streams[1].respond(requestError("denied"));
  const results = await settled;
  assert.equal(results[0].status, "rejected");
  assert.equal(results[1].status, "rejected");

  const retry = session.publishTrack("ns", "bad");
  assert.equal(streams.length, 3);
  await waitForWrites([streams[2]]);
  assert.deepEqual(
    streams[2].writes[0],
    encode_publish(4n, encoder.encode("ns"), encoder.encode("bad"), 2n)
  );
  streams[2].respond(REQUEST_OK);
  await retry;
});

test("subscribe coalesces same-track requests and clears after failure", async (t) => {
  const { session, transport } = await connectFakeSession(t);
  const streams = [];
  transport.createBidirectionalStream = async () => {
    const stream = makeBidiStream();
    streams.push(stream);
    return stream.stream;
  };

  const first = session.subscribe("ns", "same");
  const second = session.subscribe("ns", "same");
  assert.equal(streams.length, 1);
  await waitForWrites([streams[0]]);
  assert.deepEqual(
    streams[0].writes[0],
    encode_subscribe(0n, encoder.encode("ns"), encoder.encode("same"))
  );
  streams[0].respond(subscribeOk(7));
  await Promise.all([first, second]);

  await session.subscribe("ns", "same");
  assert.equal(streams.length, 1);

  const failed = [
    session.subscribe("ns", "bad"),
    session.subscribe("ns", "bad"),
  ];
  assert.equal(streams.length, 2);
  await waitForWrites([streams[1]]);
  assert.deepEqual(
    streams[1].writes[0],
    encode_subscribe(2n, encoder.encode("ns"), encoder.encode("bad"))
  );
  const settled = Promise.allSettled(failed);
  streams[1].respond(requestError("denied"));
  const results = await settled;
  assert.equal(results[0].status, "rejected");
  assert.equal(results[1].status, "rejected");

  const retry = session.subscribe("ns", "bad");
  assert.equal(streams.length, 3);
  await waitForWrites([streams[2]]);
  assert.deepEqual(
    streams[2].writes[0],
    encode_subscribe(4n, encoder.encode("ns"), encoder.encode("bad"))
  );
  streams[2].respond(subscribeOk(9));
  await retry;
});

test("session close clears pending publish and subscribe requests", async (t) => {
  const firstTransport = new FakeWebTransport();
  const secondTransport = new FakeWebTransport();
  const installed = installFakeTransports(t);
  installed.enqueue(firstTransport);
  installed.enqueue(secondTransport);

  const session = new MoqtSession({ url: "https://127.0.0.1:1/" });
  await session.connect();
  const firstStreams = [];
  firstTransport.createBidirectionalStream = async () => {
    const stream = makeBidiStream();
    firstStreams.push(stream);
    return stream.stream;
  };

  const oldPublish = session.publishTrack("ns", "track");
  const oldSubscribe = session.subscribe("ns", "sub");
  assert.equal(firstStreams.length, 2);
  await waitForWrites(firstStreams);
  const oldPublishResult = oldPublish.then(
    () => "resolved",
    (error) => error.message
  );
  const oldSubscribeResult = oldSubscribe.then(
    () => "resolved",
    (error) => error.message
  );

  session.close();
  await session.connect();

  const newStreams = [];
  secondTransport.createBidirectionalStream = async () => {
    const stream = makeBidiStream();
    newStreams.push(stream);
    return stream.stream;
  };
  const newPublish = session.publishTrack("ns", "track");
  const newSubscribe = session.subscribe("ns", "sub");
  assert.equal(newStreams.length, 2);
  await waitForWrites(newStreams);
  assert.deepEqual(
    newStreams[0].writes[0],
    encode_publish(0n, encoder.encode("ns"), encoder.encode("track"), 0n)
  );
  assert.deepEqual(
    newStreams[1].writes[0],
    encode_subscribe(2n, encoder.encode("ns"), encoder.encode("sub"))
  );

  firstStreams[0].respond(REQUEST_OK);
  firstStreams[1].respond(subscribeOk(11));
  assert.match(String(await oldPublishResult), /closed/);
  assert.match(String(await oldSubscribeResult), /closed/);

  newStreams[0].respond(REQUEST_OK);
  newStreams[1].respond(subscribeOk(12));
  await Promise.all([newPublish, newSubscribe]);
});

test("disconnected track operations return rejected promises", async () => {
  const session = new MoqtSession({ url: "https://127.0.0.1:1/" });
  await assert.rejects(session.publishTrack("ns", "track"), /not connected/);
  await assert.rejects(session.subscribe("ns", "track"), /not connected/);
});

test("unsubscribe cancels a pending subscription and permits a fresh one", async (t) => {
  const { session, transport } = await connectFakeSession(t);
  const streams = [];
  transport.createBidirectionalStream = async () => {
    const stream = makeBidiStream();
    streams.push(stream);
    return stream.stream;
  };
  const opening = session.subscribe("ns", "track");
  const cancelled = assert.rejects(opening, /cancelled/);
  await waitForWrites(streams);
  await session.unsubscribe("ns", "track");
  await cancelled;
  const reopened = session.subscribe("ns", "track");
  assert.equal(streams.length, 2);
  await waitForWrites([streams[1]]);
  streams[1].respond(subscribeOk(9));
  await reopened;
});
