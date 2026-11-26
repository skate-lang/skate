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
[`[files] read` or `write`](../tools/grants.md#files).

Writing tests in `*.test.sk8` files: [`test`](#test), [`describe`](#describe) and the
assertions, and the stand-ins a test uses for the network, the
clock, programs and channels.
`import @skate.test [describe, test, assertEqual];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Functions and constants](#functions-and-constants)

**All names:** [`EventStreamClient`](#EventStreamClient) · [`LogEntry`](#LogEntry) · [`WebSocketClient`](#WebSocketClient) · [`advanceTime`](#advanceTime) · [`assert`](#assert) · [`assertEqual`](#assertEqual) · [`close` (EventStreamClient)](#EventStreamClient.close) · [`close` (WebSocketClient)](#WebSocketClient.close) · [`closed` (EventStreamClient)](#EventStreamClient.closed) · [`closed` (WebSocketClient)](#WebSocketClient.closed) · [`connectEventStream`](#connectEventStream) · [`connectWebSocket`](#connectWebSocket) · [`createResponse`](#createResponse) · [`describe`](#describe) · [`intercept`](#intercept) · [`interceptChannels`](#interceptChannels) · [`interceptCommand`](#interceptCommand) · [`loseMessages`](#loseMessages) · [`readLog`](#readLog) · [`readRequests`](#readRequests) · [`received` (EventStreamClient)](#EventStreamClient.received) · [`received` (WebSocketClient)](#WebSocketClient.received) · [`receivedBytes`](#WebSocketClient.receivedBytes) · [`response` (EventStreamClient)](#EventStreamClient.response) · [`response` (WebSocketClient)](#WebSocketClient.response) · [`sendBytes`](#WebSocketClient.sendBytes) · [`sendText`](#WebSocketClient.sendText) · [`test`](#test)

How test files are found and run is in
[*Test files*](../language/files-and-imports.md#test-files), and the
command that runs them is [`skate test`](../tools/test.md).

## Recipes {#recipes}

#### Calling the app {#calling-the-app}

A test calls the app's functions the way the server does, with a
context of its own: `app.onRequest(request, createResponse(), mine)`
and `app.onStart(mine)`. It builds its request with
[`@skate.http.Request.create`](http.md#Request.create), as a program builds one to send:
`Request.create('GET', '/users?page=2')` takes the path apart as the
server does (a `query`, headers and a body are optional parameters).
[`createResponse`](#createResponse) gives the seed response with the server's defaults.
`onRequest` returns its response, so the test reads it directly:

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
A test reads its log there rather than through a logger it passes
in, since a logger that kept entries would need state Skate programs
don't have; a `Log` that does nothing is easy to write if a test
wants silence. Under `skate test`, each test's entries are kept,
every level whatever `skate.toml` says, and a failing test's report
shows them under its failure (`--format=json` lists them per test);
a passing test's stay out of the way.

#### The files a test starts with {#files}

**A test declares the files its world starts with**, and the runner
puts them in the folder before the body runs, as a deployment puts
files in place: `test('makes a thumbnail', files = Map({
'photos/cat.png': embedFile('test/fixtures/cat.png') }), () => { …
})`. That's how a test gets a file the program may only read
(`[files] read`), which the program can't make.

**Nothing the program can call gets round `[files]`**: the body and
everything it calls run under the grants as they are, so code that
writes into a read-only folder is refused in a test exactly as in
production. A declared path must be relative, inside the folder (no
`..`, no `/` at either end) and one `[files]` lets the code under
test open; otherwise the test fails before its body runs, saying
which rule and what to write.

## Types {#types}

### LogEntry {#LogEntry}

```sk8
type LogEntry = {
    level: Level,
    message: string,
}
```

One entry the program logged: its level, and the message as it was
written, before the log escaped it.

### WebSocketClient {#WebSocketClient}

```sk8
type WebSocketClient = native
```

The client's end of a WebSocket connection, from [`connectWebSocket`](#connectWebSocket).

#### response {#WebSocketClient.response}

```sk8
property response = (self: WebSocketClient): Response
```

What the app answered the handshake with: the 101, or the refusal.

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

Every text message the server sent so far, oldest first.

#### receivedBytes {#WebSocketClient.receivedBytes}

```sk8
property receivedBytes = (self: WebSocketClient): bytes[]
```

Every binary message the server sent so far, oldest first: the
counterpart of `received`, as `sendBytes` is of `sendText`.

#### close {#WebSocketClient.close}

```sk8
constant close = (self: WebSocketClient, code: integer = CloseCode.normal, reason: string = ''): void
```

Closes the connection from the client's side, and the handler's
`onClose` is told `code` and `reason`. Closing again does nothing.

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

What the app answered with: the stream's 200, or what it answered
instead.

#### received {#EventStreamClient.received}

```sk8
property received = (self: EventStreamClient): string[]
```

The data of every message the server sent so far, oldest first, as
the browser's `onmessage` would be given it.

#### close {#EventStreamClient.close}

```sk8
constant close = (self: EventStreamClient): void
```

Closes the stream from the client's side, as a closed tab does, and
the handler's `onClose` runs. Closing again does nothing.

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

Runs `body` as a test named `name`, as a run of its own, in a fresh,
empty folder of its own where relative paths start. Every folder
`skate.toml`'s `[files]` lists is in it, empty, and so is each of
`files`, placed by the runner before `body` runs, as a deployment puts
files in place: `test('makes a thumbnail', files = Map({
'photos/cat.png': embedFile('test/fixtures/cat.png') }), () => { … })`.
A path is relative to the folder, and must be one `[files]` lets the
code under test open; `body` runs under the grants as they are, so a
file it may only read, it can't write.

### assert {#assert}

```sk8
constant assert = (condition: boolean): void
```

Fails the test when `condition` is `false`, and says only that: to
see what the values were, use [`assertEqual`](#assertEqual). It doesn't look inside
its condition, so evaluating it anywhere else would behave the same.
A failed assertion panics and fails that test; the others still run,
and the report shows its trace.

### assertEqual {#assertEqual}

```sk8
constant assertEqual = (actual: $Value, expected: $Value): void
```

Fails the test when `actual` isn't `expected`, showing both and, for
records, the fields that differ.

### createResponse {#createResponse}

```sk8
constant createResponse = (): Response
```

The seed response the server would hand `onRequest`, carrying the
same defaults, so a test and the server reach one by the same route.

### readLog {#readLog}

```sk8
constant readLog = (): LogEntry[]
```

Every entry this test has logged so far, oldest first, at every level
whatever `skate.toml` says. A test reads what its code logged here
rather than through a logger of its own, since a logger that kept
entries would need state Skate programs don't have.

### intercept {#intercept}

```sk8
constant intercept = (client: HttpClient, handler: (request: Request, response: Response) => Response): void
```

Answers `client`'s requests with `handler` for the rest of this test,
instead of the network: the handler gets each request as it would have
been sent (the client's headers added, the URL the client's
destination) and a fresh response, and returns the reply, as a route
does. Under `skate test` a client that isn't intercepted refuses to
send, so a test never reaches a real service by accident.

### interceptCommand {#interceptCommand}

```sk8
constant interceptCommand = (command: Command, handler: (arguments: string[], input: bytes, directory: string | null) => Result<CommandOutput, RunError>): void
```

Answers `command`'s runs with `handler` for the rest of this test,
instead of a program: the handler gets the arguments the program would
(the command's `fixedArguments`, then the run's), its input, and the
folder it would start in, after the checks a run makes first (an
argument holding a NUL, a `directory` `[files]` doesn't grant), and
returns what `run` returns, so a test can answer with an `ExitError`
as well as a `CommandOutput`. Under `skate test` a command that isn't
intercepted refuses to run, so a test never starts a program by
accident.

### readRequests {#readRequests}

```sk8
constant readRequests = (): Request[]
```

Every request this test sent through an intercepted client, oldest
first, as it was sent: what a test checks a call was made with.

### advanceTime {#advanceTime}

```sk8
constant advanceTime = (by: Duration): void
```

Moves this test's clock forward by `by`, running every timer that
comes due on the way, in order, each as a run of its own at its own
time: a timer that sets itself again runs as often as the span covers.
`Timestamp.now()` follows the test's clock once this is called; a test
that never calls it sees the real time. A timer that's due already
runs at `advanceTime(Duration.fromSeconds(0))`.

### connectWebSocket {#connectWebSocket}

```sk8
constant connectWebSocket = (application: Application<$Context>, request: Request): WebSocketClient
```

A WebSocket connection to `application`, with no network and no
server: `request` is sent to its `onRequest` as a handshake (the
handshake's headers are added; give it `origin` and `host` to test
what `upgrade` checks), and if it upgrades, the connection opens and
its handler's `onOpen` has run when this returns. Each `sendText` or
`sendBytes` runs the handler's function there and then, as a run of
its own, so what it sent is in `received` (or `receivedBytes`) on
the next line. What was sent to the connection from elsewhere (a
group's send, another connection's run) is read when the test next
uses the client, and a close sent that way closes it then, running
`onClose`: a client the test leaves alone isn't reading, and falls
behind as a slow one would. The profile's
`[websockets]` limits apply, and close it with the codes the server
uses. A failure in a function is logged, as the server logs it.

### connectEventStream {#connectEventStream}

```sk8
constant connectEventStream = (application: Application<$Context>, request: Request): EventStreamClient
```

An event stream from `application`, read as a browser's `EventSource`
reads one, with no network and no server: `request` is sent to its
`onRequest`, and if it answers with `setEventStream`, the stream opens
and its handler's `onOpen` has run when this returns. What was sent to
the stream (by `onOpen`, a group, another connection's run) is read
when the test next uses the client, written in the stream's format
and read back as the browser reads it, and an end sent that way ends
it then, running `onClose`: a client the test leaves alone isn't
reading, and falls behind as a slow one would. The profile's
`[eventStreams]` limits apply. A failure in a function is logged, as
the server logs it.

### interceptChannels {#interceptChannels}

```sk8
constant interceptChannels = (): void
```

For the rest of this test, a publish to any channel runs this test's
subscriber to it here, as a run of its own: on a Redis at once, before
`publish` returns, with nothing sent; on Postgres when the database
delivers it, at once outside a transaction and at commit inside one,
since the publish goes through the database. Without it, `subscribe`
and `publish` panic under `skate test`, so a test never reaches a
real server by accident.

### loseMessages {#loseMessages}

```sk8
constant loseMessages = (channel: Channel): void
```

Runs the `onMissed` of this test's subscription to `channel`, at once,
as a run of its own, as a lost connection or a process falling behind
would: the function that matters most on a bad day is otherwise the
one no test runs.

Source: `packages/skate/test.sk8`
