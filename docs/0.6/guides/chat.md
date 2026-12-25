# Chat: WebSockets that end with the session

This is a two-way chat over WebSockets, with Redis, for signed-in visitors only. It has these parts:

- **A middleware around the chat route's handshake** refuses a visitor who has no session.
- **The connection's state** is its room and how many lines it has said. The state never says who the visitor is: the handler reads that from the session for every line.
- **`sessions.guard`** makes the connection last only as long as the session ([*Cookies, locks and sessions*](../std/session.md)).
- **A `Broadcast`** sends every line to the room. It uses the same Redis that keeps the sessions, so when a visitor signs out on one server, their connections close on all the servers.

The tests, `src/index.test.sk8` beside the app, use a real Redis and intercept its channels. The tests of `skate serve` also serve this app from two processes at once.

<!-- example: examples/chat/src/index.sk8 -->
```sk8
// A chat over WebSockets, for visitors who have said who they are: each
// line goes to everyone in the room, on every server, through a
// `Broadcast` on a Redis channel; a connection lasts as long as its
// visitor's session, which lives on the same Redis, so signing out on
// one server closes the visitor's connections on all of them
// (`@skate.broadcast.sk8`).
//
// `skate-test`'s Redis test runs `index.test.sk8` against a throwaway
// `redis-server` that `REDIS_URL` names, and `skate-serve`'s
// `channels.rs` serves it, two processes at once.

import @skate.broadcast [Broadcast];
import @skate.channel [Channel];
import @skate.http [Application, Forbidden, Handler, Request, Response, Routes];
import @skate.http.websocket [CloseCode, WebSocket, WebSocketHandler];
import @skate.process [Environment];
import @skate.redis [Redis];
import @skate.session [SessionBackend, SessionStore];

// Who a visitor is: what the session holds, read afresh for every line,
// so a new name shows from the next line on.
export type Visitor = { name: string };

export type Context = { members: Broadcast, sessions: SessionStore<Visitor> };

// What a connection keeps between its messages: its room, and how many
// lines it has said. Never who the visitor is: that's the session's.
type Seat = { room: string, said: integer };

type Settings = { REDIS_URL: string };

constant settings = Environment.decode(Settings, Environment.read()) ?? panic('set REDIS_URL');

constant cache = Redis.configure(settings.REDIS_URL) ?? panic('a Redis URL');

// The most lines one connection may say.
constant limit = 1000;

constant inRoom = (room: string): string => `room:{room}`;

constant join = (socket: WebSocket, seat: Seat, context: Context): Result<Seat, Error> => {
    context.members.add(socket, inRoom(seat.room));
    return ok(seat);
};

// Once per message, each a separate call. What it returns is the state
// the next message sees.
constant say = (
    socket: WebSocket,
    seat: Seat,
    text: string,
    context: Context,
): Result<Seat, Error> => {
    if (seat.said >= limit) {
        socket.close(CloseCode.policyViolation, 'too many lines');
        return ok(seat);
    }
    // The name as the session has it now, through the request that
    // opened the connection. No session any more: nothing is said.
    constant visitor = try context.sessions.read(socket.request) ?? return ok(seat);
    try context.members.sendJson(
        inRoom(seat.room),
        type { from: string, text: string },
        { from: visitor.name, text },
    );
    return ok(Seat({ room: seat.room, said: seat.said + 1 }));
};

constant chat = WebSocketHandler.create(onOpen = join, onTextMessage = say);

// What the routes below `requireVisitor` are given: only it makes one,
// so a handler that takes one can't be reached by a visitor with no
// session.
type VisitorContext extends Context = { visitor: Visitor };

// A middleware: refuses a visitor with no session before the route's handler
// runs, and hands the rest on with who they are.
constant requireVisitor = (
    request: Request,
    response: Response,
    next: Handler<VisitorContext>,
    context: Context,
): Result<Response, Error> => {
    constant visitor = try context.sessions.read(request) ??
        fail Forbidden({ reason: 'say who you are first' });
    return next(request, response, VisitorContext({ ...context, visitor }));
};

// `GET /chat/:room`, sent by `new WebSocket(…)`: an ordinary route,
// below `requireVisitor`, so its middleware runs around the handshake. It
// answers with the upgrade, which checks the handshake and the
// `Origin`. `guard` wraps the handler so the connection ends when the
// session does (close code 3000) and keeps the session from going idle
// meanwhile. The connection's functions take a plain `Context`: `say`
// reads the visitor's name afresh for each line, rather than the one
// the middleware read at the handshake.
constant handleChat = (
    request: Request<{ room: string }>,
    response: Response,
    context: VisitorContext,
): Result<Response, Error> => {
    constant seat = Seat({ room: request.params.room, said: 0 });
    return response.upgrade(request, context.sessions.guard(chat), context, seat);
};

type SignIn = { name: string };

// `POST /signin`, with the name: a session of its own, under a new
// identifier.
constant handleSignIn = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant form = try request.decodeJson(SignIn);
    constant session = try context.sessions.lock(request);
    return session.save(response.setText('signed in'), Visitor({ name: form.name }), renew = true);
};

// `POST /signout`: the session ends, and with it every connection it
// opened, on every server.
constant handleSignOut = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant session = try context.sessions.lock(request);
    return session.remove(response.setText('signed out'));
};

// Signing in and out are for anyone; the chat is for visitors who have.
constant pages = Routes.create(Context)
    .add('POST', '/signin', handleSignIn)
    .add('POST', '/signout', handleSignOut)
    .addMiddleware(requireVisitor)
    .add('GET', '/chat/:room', handleChat)
    .finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({
        members: Broadcast.create(Channel.configure(cache, 'chat-lines') ?? panic('a channel')),
        // A session that ends is announced on the same Redis, so its
        // connections on every server close.
        sessions: SessionStore.create(
            Visitor,
            SessionBackend.fromRedis(cache),
            endedChannel = Channel.configure(cache, 'skate:session-ended') ?? panic('a channel'),
        ) ?? panic('a session store'),
    }),
    onRequest = respond,
);
```
