# @skate.test

```sk8
import @skate.test [
    describe,
    test,
    assert,
    assertEqual,
    createResponse,
    LogEntry,
    readLog,
    intercept,
    interceptCommand,
    readRequests,
    advanceTime,
    connectWebSocket,
    WebSocketClient,
    connectEventStream,
    EventStreamClient,
    interceptChannels,
    loseMessages,
];
```

Needs each path in [`test`](#test)'s `files` in
[`[files] read` or `write`](../tools/permissions.md#files).

Writing tests in `*.test.sk8` files: [`test`](#test), [`describe`](#describe), the
assertions, and the stand-ins (replacements) that a test uses for the network, the
clock, programs, and channels.
`import @skate.test [describe, test, assertEqual];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`EventStreamClient`](#EventStreamClient) · [`LogEntry`](#LogEntry) · [`WebSocketClient`](#WebSocketClient) · [`advanceTime`](#advanceTime) · [`assert`](#assert) · [`assertEqual`](#assertEqual) · [`close` (EventStreamClient)](#EventStreamClient.close) · [`close` (WebSocketClient)](#WebSocketClient.close) · [`closed` (EventStreamClient)](#EventStreamClient.closed) · [`closed` (WebSocketClient)](#WebSocketClient.closed) · [`connectEventStream`](#connectEventStream) · [`connectWebSocket`](#connectWebSocket) · [`createResponse`](#createResponse) · [`describe`](#describe) · [`intercept`](#intercept) · [`interceptChannels`](#interceptChannels) · [`interceptCommand`](#interceptCommand) · [`loseMessages`](#loseMessages) · [`readLog`](#readLog) · [`readRequests`](#readRequests) · [`received` (EventStreamClient)](#EventStreamClient.received) · [`received` (WebSocketClient)](#WebSocketClient.received) · [`receivedBytes`](#WebSocketClient.receivedBytes) · [`response` (EventStreamClient)](#EventStreamClient.response) · [`response` (WebSocketClient)](#WebSocketClient.response) · [`sendBytes`](#WebSocketClient.sendBytes) · [`sendText`](#WebSocketClient.sendText) · [`test`](#test)

[*Test files*](../language/files-and-imports.md#test-files) says how
test files are found and run. The command that runs them is
[`skate test`](../tools/test.md).

## Recipes {#recipes}

#### Calling the app {#calling-the-app}

A test calls the app's functions as the server does, with a context
of its own: `app.onRequest(request, createResponse(), mine)` and
`app.onStart(mine)`. It builds its request with
[`@skate.http.Request.create`](http.md#Request.create), as a program builds one to send.
`Request.create('GET', '/users?page=2')` takes the path apart as the
server does (a `query`, headers, and a body are optional
parameters). [`createResponse`](#createResponse) gives the initial response with the
server's defaults. `onRequest` returns its response, so the test
reads it directly:

```sk8
import @skate.http [Application, Request, Response];

constant app = Application.create(
    onRequest = (request: Request, response: Response): Response => response.setText('hello'),
);

test('says hello', () => {
    assertEqual(app.onRequest(Request.create('GET', '/'), createResponse(), app.context).status, 200);
});
```

#### What the code logged {#log}

[`readLog`](#readLog) gives what the code has logged so far, oldest first, as
[`LogEntry`](#LogEntry) records (`level`, and `message` as written):
`assertEqual(readLog().map((e) => e.message), ['read 3 entries'])`.
A test reads its log there, not through a logger that it passes in,
because a logger that kept entries would need state that Skate
programs don't have. If a test wants silence, a `Log` that does
nothing is easy to write.

`skate test` keeps each test's entries, at every level, whatever
`skate.toml` says. A failing test's report shows them under its
failure (`--format=json` lists them for each test). A passing test's
entries aren't shown there.

#### The files a test starts with {#files}

**A test declares the files that its folder starts with.** The
runner puts them there before the body runs, as a deployment puts
files in place: `test('makes a thumbnail', files = Map({
'photos/cat.png': embedFile('test/fixtures/cat.png') }), () => { …
})`. That's how a test gets a file that the program may only read
(`[files] read`), because the program can't make it.

**Nothing that the program can call avoids `[files]`.** The body and
everything it calls run under the permissions as they are, so code that
writes into a read-only folder is refused in a test exactly as in
production. A declared path must be relative, inside the folder (no
`..`, and no `/` at either end), and one that `[files]` lets the
code under test open. Otherwise, the test fails before its body
runs, and says which rule was broken and what to write.

## Types {#types}

### LogEntry {#LogEntry}

```sk8
type LogEntry = {
    level: Level,
    message: string,
}
```

One entry that the program logged: its level, and the message as the
program wrote it, before the log escaped it.

### WebSocketClient {#WebSocketClient}

```sk8
type WebSocketClient = native
```

The client's end of a WebSocket connection, from [`connectWebSocket`](#connectWebSocket).

#### response {#WebSocketClient.response}

```sk8
property response = (self: WebSocketClient): Response
```

The app's answer to the handshake: the 101, or the error response.

#### sendText {#WebSocketClient.sendText}

```sk8
constant sendText = (self: WebSocketClient, text: string): void
```

Sends `text` as a message from the client.

#### sendBytes {#WebSocketClient.sendBytes}

```sk8
constant sendBytes = (self: WebSocketClient, data: bytes): void
```

Sends `data` as a binary message from the client.

#### received {#WebSocketClient.received}

```sk8
property received = (self: WebSocketClient): string[]
```

Every text message the server has sent so far, oldest first.

#### receivedBytes {#WebSocketClient.receivedBytes}

```sk8
property receivedBytes = (self: WebSocketClient): bytes[]
```

Every binary message the server has sent so far, oldest first: the
counterpart of `received`, as `sendBytes` is of `sendText`.

#### close {#WebSocketClient.close}

```sk8
constant close = (self: WebSocketClient, code: integer = CloseCode.normal, reason: string = ''): void
```

Closes the connection from the client's side. The handler's
`onClose` gets `code` and `reason`. Closing again does nothing.

#### closed {#WebSocketClient.closed}

```sk8
property closed = (self: WebSocketClient): Closed | null
```

How the connection closed, by either side, or `null` while it's open.

### EventStreamClient {#EventStreamClient}

```sk8
type EventStreamClient = native
```

The browser's end of an event stream, from [`connectEventStream`](#connectEventStream).

#### response {#EventStreamClient.response}

```sk8
property response = (self: EventStreamClient): Response
```

The app's answer: the stream's 200, or what it answered instead.

#### received {#EventStreamClient.received}

```sk8
property received = (self: EventStreamClient): string[]
```

The data of every message the server has sent so far, oldest first,
as the browser's `onmessage` would get it.

#### close {#EventStreamClient.close}

```sk8
constant close = (self: EventStreamClient): void
```

Closes the stream from the client's side, as closing a browser tab
does, and runs the handler's `onClose`. Closing again does nothing.

#### closed {#EventStreamClient.closed}

```sk8
property closed = (self: EventStreamClient): boolean
```

Whether the stream has ended, from either side.

## Functions and constants {#functions-and-constants}

### describe {#describe}

```sk8
constant describe = (name: string, body: () => void): void
```

Groups the tests `body` declares under `name`:
`describe('users', () => { test(…); })`.

### test {#test}

```sk8
constant test = (name: string, body: () => void, files: Map<string, EmbeddedFile> = Map()): void
```

Runs `body` as a test named `name`. Each test runs separately, in
a new, empty folder of its own where relative paths start. The
runner puts every folder that `skate.toml`'s `[files]` lists in it,
empty, and then each of `files`, before `body` runs, as a deployment
puts files in place: `test('makes a thumbnail', files = Map({
'photos/cat.png': embedFile('test/fixtures/cat.png') }), () => { …
})`. A path is relative to the folder, and must be one that
`[files]` lets the code under test open. `body` runs under the
permissions as they are, so it can't write a file that it may only read.

### assert {#assert}

```sk8
constant assert = (condition: boolean): void
```

Fails the test when `condition` is `false`, and says only that. To
see what the values were, use [`assertEqual`](#assertEqual). `assert` doesn't look
inside its condition, so evaluating the condition anywhere else
would behave the same. A failed assertion panics and fails that
test. The others still run, and the report shows the assertion's
trace.

### assertEqual {#assertEqual}

```sk8
constant assertEqual = (actual: $Value, expected: $Value): void
```

Fails the test when `actual` isn't equal to `expected`. It shows
both and, for records, the fields that differ.

### createResponse {#createResponse}

```sk8
constant createResponse = (): Response
```

The initial response that the server would give `onRequest`, with the
same defaults. A test and the server get it in the same way.

### readLog {#readLog}

```sk8
constant readLog = (): LogEntry[]
```

Every entry this test has logged so far, oldest first, at every
level, whatever `skate.toml` says. A test reads what its code logged
here, not through a logger of its own, because a logger that kept
entries would need state that Skate programs don't have.

### intercept {#intercept}

```sk8
constant intercept = (client: HttpClient, handler: (request: Request, response: Response) => Response): void
```

Answers `client`'s requests with `handler` for the rest of this
test, instead of the network. The handler gets each request as it
would have been sent (with the client's headers added, and the
client's destination as its URL) and a fresh response. It returns
the reply, as a route does. Under `skate test`, a client that isn't
intercepted refuses to send, so a test never reaches a real service
by accident.

### interceptCommand {#interceptCommand}

```sk8
constant interceptCommand = (command: Command, handler: (arguments: string[], input: bytes, directory: string | null) => Result<CommandOutput, RunError>): void
```

Answers `command`'s runs with `handler` for the rest of this test,
instead of a program. The handler gets the arguments that the
program would get (the command's `fixedArguments`, then the run's),
its input, and the folder it would start in. The checks that a run
makes come first (an argument that holds a NUL, or a `directory`
that `[files]` doesn't allow). The handler returns what `run`
returns, so a test can answer with an `ExitError` as well as a
`CommandOutput`. Under `skate test`, a command that isn't
intercepted refuses to run, so a test never starts a program by
accident.

### readRequests {#readRequests}

```sk8
constant readRequests = (): Request[]
```

Every request that this test sent through an intercepted client,
oldest first, as it was sent. A test uses it to check what a call
was made with.

### advanceTime {#advanceTime}

```sk8
constant advanceTime = (by: Duration): void
```

Moves this test's clock forward by `by`. It runs every timer that
comes due on the way, in order, each as a separate call at its own
time. A timer that sets itself again runs as often as `by` covers.
`Timestamp.now()` follows the test's clock once a test calls this,
and a test that never calls it sees the real time. To run a timer
that's due already, call `advanceTime(Duration.fromSeconds(0))`.

### connectWebSocket {#connectWebSocket}

```sk8
constant connectWebSocket = (application: Application<$Context>, request: Request): WebSocketClient
```

A WebSocket connection to `application`, with no network and no
server. `request` is sent to its `onRequest` as a handshake. The
handshake's headers are added; to test what `upgrade` checks, give
the request `origin` and `host`. If the application upgrades, the
connection is open and its handler's `onOpen` has run when this
returns.

Each `sendText` or `sendBytes` runs the handler's function at once,
as a separate call, so what the handler sent is in `received` (or
`receivedBytes`) on the next line. A message can also be sent to the
connection from elsewhere (a group's send, or another connection's
run). The client reads it when the test next uses the client. A
close sent that way closes the connection then, and runs `onClose`.
A client that the test leaves alone isn't reading, so it falls
behind as a slow one would.

The profile's `[websockets]` limits apply, and close the connection
with the codes that the server uses. A failure in a function is
logged, as the server logs it.

### connectEventStream {#connectEventStream}

```sk8
constant connectEventStream = (application: Application<$Context>, request: Request): EventStreamClient
```

An event stream from `application`, read as a browser's
`EventSource` reads one, with no network and no server. `request` is
sent to its `onRequest`. If that answers with `setEventStream`, the
stream is open and its handler's `onOpen` has run when this returns.

What was sent to the stream (by `onOpen`, a group, or another
connection's run) is read when the test next uses the client. It's
written in the stream's format, and read back as the browser reads
it. An end sent that way ends the stream then, and runs `onClose`. A
client that the test leaves alone isn't reading, so it falls behind
as a slow one would.

The profile's `[eventStreams]` limits apply. A failure in a function
is logged, as the server logs it.

### interceptChannels {#interceptChannels}

```sk8
constant interceptChannels = (): void
```

Runs this test's subscriber here when code publishes to a channel,
for the rest of this test. This covers every channel, and each
message is a separate call. On Redis, the subscriber runs at once,
before `publish` returns, and nothing is sent. On Postgres, the
publish goes through the database, so the subscriber runs when the
database delivers the message: at once outside a transaction, and at
commit inside one. If a test doesn't call this, `subscribe` and
`publish` panic under `skate test`, so a test never reaches a real
server by accident.

### loseMessages {#loseMessages}

```sk8
constant loseMessages = (channel: Channel): void
```

Runs the `onMissed` of this test's subscription to `channel`, at
once, as a separate call, as a lost connection or a process that
falls behind would. Without this, no test would run that function,
and it matters most when something goes wrong.

Source: `packages/skate/test.sk8`
