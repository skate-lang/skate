//! What each package's code can do by itself: its capabilities, inferred
//! from the standard-library functions it reaches.
//!
//! This is sound because only the standard library may declare a
//! `native` (`resolve.rs`): a package has no other way to reach the
//! machine, so what it reaches through `@skate` is an upper bound on what
//! it can do. Using a value it was handed (a `Database` the app
//! configured) needs nothing: only opening one does.

use std::collections::BTreeMap;
use std::ops::Range;

use skate_diagnostics::FileId;

use crate::ir::FunctionId;
use skate_diagnostics::{Diagnostic, Span};

use crate::{Analysis, Program};

/// One reason a package needs a capability: the standard-library
/// function reached, and the package's own function that reaches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    pub capability: &'static str,
    /// `Database.configure`.
    pub through: String,
    /// The package's function, and where it's declared.
    pub function: String,
    pub file: FileId,
    pub at: Range<usize>,
}

/// The capabilities a standard-library function needs. Only the ones
/// that reach out of the program are listed; everything else, a value's
/// own operations included, needs none, and every such native is in
/// [`NEEDS_NONE`].
pub fn classify(symbol: &str) -> &'static [&'static str] {
    match symbol {
        // Opening a database: its URL decides whether it's a file or a
        // server, often only at run time, so both.
        "@skate.sql.Database.configure" => &["network", "files"],
        // Making an HTTP client: it's bound to a destination it will
        // reach. Sending through one the app made needs nothing, as for
        // a `Database`.
        "@skate.http.HttpClient.configure" => &["network"],
        // Naming a program to run, which, once started, reaches whatever
        // its user can. Running one the app configured needs nothing, as
        // for an `HttpClient`: the app chose the program.
        "@skate.command.Command.configure" => &["commands"],
        // Naming a Redis server: a host it will reach, or a socket, which
        // is a file, so both, as for a database.
        "@skate.redis.Redis.configure" => &["network", "files"],
        // Every `File` function on a path, and opening a file by its
        // path. Reading and writing one the app opened needs nothing,
        // as for a `Database`.
        "@skate.io.FileReader.open"
        | "@skate.io.FileWriter.open"
        | "@skate.io.File.read"
        | "@skate.io.File.write"
        | "@skate.io.File.inspect"
        | "@skate.io.File.createFolder"
        | "@skate.io.File.move"
        | "@skate.io.File.copy"
        | "@skate.io.File.createTemporaryFolder"
        | "@skate.io.File.list"
        | "@skate.io.File.remove" => &["files"],
        "@skate.process.Environment.read"
        | "@skate.process.Environment.decode"
        | "@skate.process.ProfileParameters.read"
        | "@skate.process.ProfileParameters.decode" => &["environment"],
        // The profile's name isn't a secret, but it lets code behave
        // differently in production than under `skate test`, which a
        // review of a package's grant should see.
        "@skate.process.readProfileName" => &["environment"],
        "@skate.log.log" => &["log"],
        _ if symbol.starts_with("@skate.crypto.") => &["crypto"],
        "@skate.bytes.bytes.generateRandom" => &["crypto"],
        _ => &[],
    }
}

/// Every standard-library native that needs no capability, each one
/// decided. With the natives [`classify`] gives one, this is every
/// native: `every_std_native_is_classified` in `skate-program` fails
/// for a native in neither, so a new one can't be added without
/// someone deciding what it reaches.
pub const NEEDS_NONE: &[&str] = &[
    // @skate.array
    "@skate.array.$Item[].every",
    "@skate.array.$Item[].filter",
    "@skate.array.$Item[].find",
    "@skate.array.$Item[].findIndex",
    "@skate.array.$Item[].has",
    "@skate.array.$Item[].indexOf",
    "@skate.array.$Item[].insert",
    "@skate.array.$Item[].lastIndexOf",
    "@skate.array.$Item[].length",
    "@skate.array.$Item[].map",
    "@skate.array.$Item[].pop",
    "@skate.array.$Item[].push",
    "@skate.array.$Item[].reduce",
    "@skate.array.$Item[].remove",
    "@skate.array.$Item[].shift",
    "@skate.array.$Item[].slice",
    "@skate.array.$Item[].some",
    "@skate.array.$Item[].sort",
    "@skate.array.$Item[].tryMap",
    "@skate.array.string[].join",
    // @skate.bytes
    "@skate.bytes.bytes.fromBase32",
    "@skate.bytes.bytes.fromBase64",
    "@skate.bytes.bytes.fromHex",
    "@skate.bytes.bytes.length",
    "@skate.bytes.bytes.slice",
    "@skate.bytes.bytes.toBase32",
    "@skate.bytes.bytes.toBase64",
    "@skate.bytes.bytes.toHex",
    // @skate.channel: a channel is on a `Redis` the app configured, which
    // is where the network was granted; subscribing and publishing use
    // it as a command does, and what a subscription keeps between runs
    // is memory of this process, as a timer is.
    "@skate.channel.Channel.configure",
    "@skate.channel.Channel.publish",
    "@skate.channel.Channel.subscribe",
    "@skate.channel.Channel.subscribed",
    "@skate.channel.Channel.unsubscribe",
    "@skate.channel.PublishError.message",
    // @skate.command: running a program the app configured, which is
    // where the grant was needed.
    "@skate.command.Command.run",
    // @skate.compression
    "@skate.compression.compress",
    "@skate.compression.decompress",
    // @skate.diagnostics: a position the program already holds, and a
    // panic that says where the caller's source is wrong.
    "@skate.diagnostics.SourceLocation.readCaller",
    "@skate.diagnostics.refuse",
    // @skate.embed: read when the program is compiled, not from the
    // host while it runs.
    "@skate.embed.embedFile",
    "@skate.embed.embedFiles",
    // A path made from a file's name and hash: text only.
    "@skate.embed.makeHashedPath",
    // @skate.i18n: message files are read when the program is compiled, and
    // a translator chooses among them in memory.
    "@skate.i18n.Translator.create",
    "@skate.i18n.Translator.addMessages",
    "@skate.i18n.Translator.matchLocale",
    "@skate.i18n.make",
    "@skate.i18n.addMessageFiles",
    "@skate.i18n.bindLocale",
    // @skate.errors
    "@skate.errors.ConfigurationError.message",
    "@skate.errors.ConnectError.message",
    "@skate.errors.DecodeError.message",
    "@skate.errors.IndexOutOfRange.message",
    "@skate.errors.InvalidCodePoint.message",
    "@skate.errors.InvalidNumber.message",
    "@skate.errors.InvalidTimestamp.message",
    "@skate.errors.InvalidUtf8.message",
    "@skate.errors.MissingKey.message",
    "@skate.errors.OutOfRange.message",
    "@skate.errors.SimpleError.message",
    "@skate.errors.Validator.check",
    // @skate.http
    "@skate.http.@toString",
    "@skate.http.$M extends Message.addHeader",
    "@skate.http.$M extends Message.removeHeader",
    "@skate.http.$M extends Message.setForm",
    "@skate.http.$M extends Message.setHeader",
    "@skate.http.$M extends Message.setJson",
    "@skate.http.$M extends Message.setText",
    "@skate.http.checkFileRoute",
    "@skate.http.findContentType",
    "@skate.http.findFolderProblem",
    "@skate.http.findPrefixProblem",
    "@skate.http.findUnusableCharacter",
    "@skate.http.Headers.from",
    "@skate.http.Headers.getAll",
    "@skate.http.Headers.get",
    "@skate.http.Headers.has",
    "@skate.http.Headers.keys",
    // Sending through a client the app made.
    "@skate.http.HttpClient.send",
    "@skate.http.InvalidForm.message",
    "@skate.http.Message.bodyFormat",
    "@skate.http.Query.decode",
    "@skate.http.Query.from",
    "@skate.http.Query.getAll",
    "@skate.http.Query.get",
    "@skate.http.Query.has",
    "@skate.http.Query.keys",
    "@skate.http.findReasonPhrase",
    "@skate.http.Request.create",
    "@skate.http.Request.decodeForm",
    "@skate.http.Request.decodeJson",
    "@skate.http.Response.decodeJson",
    "@skate.http.Response.redirect",
    "@skate.http.Response.setBody",
    "@skate.http.attachBody",
    "@skate.http.readCookies",
    "@skate.http.Response.setHtml",
    "@skate.http.Response.setStatus",
    "@skate.http.Route.create",
    "@skate.http.Route.fill",
    "@skate.http.Route.match",
    "@skate.http.findConflicts",
    "@skate.http.readFunctionName",
    "@skate.http.checkPrefix",
    "@skate.http.RouteIndex.add",
    "@skate.http.RouteMatcher.find",
    // The profile's `[http] trustedOrigins`, which `checkOrigin` reads:
    // public settings, not secrets, and nothing outside the program.
    "@skate.http.readTrustedOrigins",
    "@skate.http.UnsupportedMediaType.message",
    "@skate.http.Url.decodeComponent",
    "@skate.http.Url.destination",
    "@skate.http.Url.encodeComponent",
    "@skate.http.Url.parse",
    // An event stream the server holds: sending to it reaches only the
    // client that opened it, as a response does.
    "@skate.http.EventStream.close",
    "@skate.http.EventStream.id",
    "@skate.http.EventStream.request",
    "@skate.http.EventStream.sendJson",
    "@skate.http.EventStream.sendText",
    "@skate.http.Response.setEventStream",
    // @skate.http.websocket: a connection the server accepted and holds,
    // the same, with messages coming in too.
    "@skate.http.websocket.accept",
    "@skate.http.websocket.checkHandshake",
    "@skate.http.websocket.WebSocket.close",
    "@skate.http.websocket.WebSocket.id",
    "@skate.http.websocket.WebSocket.protocol",
    "@skate.http.websocket.WebSocket.request",
    "@skate.http.websocket.WebSocket.sendBytes",
    "@skate.http.websocket.WebSocket.sendJson",
    "@skate.http.websocket.WebSocket.sendText",
    // @skate.http.groups: groups of those connections, WebSockets and
    // event streams alike: memory of this one process, holding
    // only connections the server accepted. Sending to a group reaches
    // the clients the program put in it, as sending to each would.
    "@skate.http.groups.ConnectionGroups.add",
    "@skate.http.groups.ConnectionGroups.close",
    "@skate.http.groups.ConnectionGroups.closeAll",
    "@skate.http.groups.ConnectionGroups.count",
    "@skate.http.groups.ConnectionGroups.create",
    "@skate.http.groups.ConnectionGroups.remove",
    "@skate.http.groups.ConnectionGroups.sendJson",
    "@skate.http.groups.ConnectionGroups.sendText",
    // @skate.image
    "@skate.image.Image.parse",
    "@skate.image.Image.resize",
    "@skate.image.Image.toJpeg",
    "@skate.image.Image.toPng",
    // @skate.iterator
    "@skate.iterator.Iterator.toArray",
    // The VM's own, which a `for` over an `Iterator` compiles to.
    "iterator_done",
    "iterator_next",
    // @skate.io: writing to standard output or error reaches no file,
    // network or secret, so a review of a package's grants learns
    // nothing from it.
    "@skate.io.print",
    "@skate.io.Stderr.flush",
    "@skate.io.Stderr.write",
    "@skate.io.Stdout.flush",
    "@skate.io.Stdout.write",
    // @skate.io: a file the app opened, read, written or closed, which
    // reaches no path but the one opening it was granted.
    "@skate.io.FileReader.close",
    "@skate.io.FileReader.read",
    "@skate.io.FileReader.readLine",
    "@skate.io.FileWriter.close",
    "@skate.io.FileWriter.flush",
    "@skate.io.FileWriter.write",
    // @skate.json
    "@skate.json.InvalidJson.message",
    "@skate.json.Json.readAs",
    "@skate.json.Json.at",
    "@skate.json.Json.decode",
    "@skate.json.Json.encode",
    "@skate.json.Json.fromData",
    "@skate.json.Json.get",
    "@skate.json.Json.isNull",
    "@skate.json.Json.keys",
    // @skate.lock: a lock among the runs of this one process. It holds
    // no data, so it carries nothing from one run to another, and it
    // reaches nothing outside the program. Holding one can make other
    // runs wait, but denial of service needs no capability.
    "@skate.lock.Lock.acquire",
    "@skate.lock.Lock.held",
    "@skate.lock.Lock.release",
    // @skate.map
    "@skate.map.Map.has",
    "@skate.map.Map.keys",
    "@skate.map.Map.length",
    "@skate.map.Map.remove",
    "@skate.map.Map.set",
    "@skate.map.Map.values",
    // @skate.html: whether a URL is one a page may load as its own,
    // read against the profile's `[html] resourceOrigins`: public
    // settings, as `trustedOrigins` are.
    "@skate.html.findResourceRefusal",
    // @skate.markdown: parsing the text it's given. A link or image in
    // it is written for the page, never fetched.
    "@skate.markdown.listHeadings",
    "@skate.markdown.renderMarkdown",
    // @skate.network: reading and writing an address's text. Nothing
    // is looked up or reached.
    "@skate.network.@compare",
    "@skate.network.@toString",
    "@skate.network.IpAddress.parse",
    "@skate.network.Cidr.parse",
    "@skate.network.Cidr.fromAddress",
    "@skate.network.Cidr.contains",
    "@skate.network.Cidr.containsCidr",
    "@skate.network.Cidr.address",
    "@skate.network.Cidr.prefixLength",
    "@skate.network.compareRanges",
    // @skate.number
    "@skate.number.decimal.clamp",
    "@skate.number.decimal.compare",
    "@skate.number.decimal.parse",
    "@skate.number.decimal.round",
    "@skate.number.decimal.toFixed",
    "@skate.number.float.clamp",
    "@skate.number.float.compare",
    "@skate.number.float.toFixed",
    "@skate.number.integer.clamp",
    "@skate.number.integer.compare",
    "@skate.number.integer.fromHex",
    "@skate.number.integer.parse",
    "@skate.number.integer.toHex",
    "@skate.number.integer.divideWhole",
    // @skate.process: timers and a shared value are memory of this one
    // process, kept for the program's own later runs. They reach nothing
    // outside the program, and what they carry from one run to another
    // the program put there itself.
    "@skate.process.Shared.create",
    "@skate.process.Shared.get",
    "@skate.process.Shared.set",
    "@skate.process.Timers.cancel",
    "@skate.process.Timers.create",
    "@skate.process.Timers.set",
    // `setLimits` changes only the running run's own limits, and never
    // past the maximum the deployment wrote in `skate.toml`, which is
    // the review of what any code may take.
    "@skate.process.setLimits",
    // @skate.qr: arithmetic on the text it's given.
    "@skate.qr.QrCode.encode",
    "@skate.qr.QrCode.toSvg",
    // @skate.ratelimit: counts this process keeps for the program's
    // own later runs, as a `Shared` value is. They reach nothing outside
    // the program.
    "@skate.ratelimit.countInProcess",
    "@skate.ratelimit.readInProcess",
    "@skate.ratelimit.resetInProcess",
    // @skate.redis: building a command from a template reaches nothing,
    // and sending one, or taking a lock there, uses a handle the app
    // configured, as a query does.
    "@skate.redis.argument",
    "@skate.redis.joined",
    "@skate.redis.CommandError.message",
    "@skate.redis.Redis.call",
    "@skate.redis.Redis.connect",
    "@skate.redis.Redis.lock",
    "@skate.redis.Redis.sendPipeline",
    "@skate.redis.sendNamedPipeline",
    "@skate.redis.words",
    // @skate.regex
    "@skate.regex.escapeText",
    "@skate.regex.literal",
    "@skate.regex.Regex.matchAll",
    "@skate.regex.Regex.matchFirst",
    "@skate.regex.Regex.matches",
    "@skate.regex.Regex.replace",
    "@skate.regex.Regex.source",
    "@skate.regex.Regex.split",
    "@skate.regex.Regex.matchWhole",
    // @skate.secret
    "@skate.secret.Secret.create",
    "@skate.secret.Secret.reveal",
    // @skate.set
    "@skate.set.Set.add",
    "@skate.set.Set.difference",
    "@skate.set.Set.has",
    "@skate.set.Set.intersection",
    "@skate.set.Set.length",
    "@skate.set.Set.remove",
    "@skate.set.Set.union",
    "@skate.set.Set.values",
    // @skate.sql: using a database the app configured.
    "@skate.sql.Database.beginTransaction",
    "@skate.sql.Database.commit",
    "@skate.sql.Database.connect",
    "@skate.sql.Database.connected",
    "@skate.sql.Database.disconnect",
    "@skate.sql.Database.execute",
    "@skate.sql.Database.fetchAll",
    "@skate.sql.Database.fetchOne",
    "@skate.sql.Database.fetchOneOrNull",
    "@skate.sql.Database.preview",
    "@skate.sql.Database.rollback",
    "@skate.sql.QueryError.message",
    "@skate.sql.RowCountError.message",
    // @skate.string
    "@skate.string.string.byteLength",
    "@skate.string.string.compare",
    "@skate.string.string.contains",
    "@skate.string.string.endsWith",
    "@skate.string.string.fromCodePoints",
    "@skate.string.string.indexOf",
    "@skate.string.string.lastIndexOf",
    "@skate.string.string.length",
    "@skate.string.string.padEnd",
    "@skate.string.string.padStart",
    "@skate.string.string.replace",
    "@skate.string.string.slice",
    "@skate.string.string.split",
    "@skate.string.string.startsWith",
    "@skate.string.string.toCodePoints",
    "@skate.string.string.toLowerCase",
    "@skate.string.string.toUpperCase",
    "@skate.string.string.trim",
    // @skate.test: the test runner's, observing the program from inside.
    "@skate.test.advanceTime",
    "@skate.test.assert",
    "@skate.test.assertEqual",
    "@skate.test.createResponse",
    "@skate.test.describe",
    "@skate.test.intercept",
    "@skate.test.interceptChannels",
    "@skate.test.interceptCommand",
    "@skate.test.loseMessages",
    "@skate.test.readLog",
    "@skate.test.readRequests",
    "@skate.test.test",
    "@skate.test.connectWebSocket",
    "@skate.test.WebSocketClient.close",
    "@skate.test.WebSocketClient.closed",
    "@skate.test.WebSocketClient.received",
    "@skate.test.WebSocketClient.receivedBytes",
    "@skate.test.WebSocketClient.response",
    "@skate.test.WebSocketClient.sendBytes",
    "@skate.test.WebSocketClient.sendText",
    "@skate.test.connectEventStream",
    "@skate.test.EventStreamClient.close",
    "@skate.test.EventStreamClient.closed",
    "@skate.test.EventStreamClient.received",
    "@skate.test.EventStreamClient.response",
    // @skate.timestamp
    "@skate.timestamp.@compare",
    "@skate.timestamp.@toString",
    "@skate.timestamp.Duration.parse",
    "@skate.timestamp.Duration.toIso",
    "@skate.timestamp.Timestamp.fromMicroseconds",
    "@skate.timestamp.Timestamp.fromMilliseconds",
    "@skate.timestamp.Timestamp.fromSeconds",
    // There is no `clock` capability.
    "@skate.timestamp.Timestamp.now",
    "@skate.timestamp.Timestamp.parse",
    "@skate.timestamp.Timestamp.toIso",
    "@skate.timestamp.Timestamp.toMicroseconds",
    "@skate.timestamp.Timestamp.toMilliseconds",
    "@skate.timestamp.Timestamp.toSeconds",
    // @skate.toml: reading the text it's given, which a program has
    // already read from wherever it came from.
    "@skate.toml.InvalidToml.message",
    "@skate.toml.Toml.decode",
    // @skate.xml: checking markup the program built is a whole document.
    "@skate.xml.findDocumentProblem",
    // The language's own.
    "bytes_from_text",
    "map_from_record",
];

/// The key [`capabilities`] uses for the project's own files.
pub const PROJECT: &str = "";

/// For each package in the program, and the project itself under
/// [`PROJECT`], every capability its own code needs, with its first use.
pub fn capabilities(program: &Program, analysis: &Analysis) -> BTreeMap<String, Vec<Use>> {
    let module = &analysis.module;
    // `None` for the standard library; the project is `PROJECT`.
    let owner = |id: FunctionId| -> Option<String> {
        let info = program.info(module.function(id).file);
        if info.is_std {
            None
        } else {
            Some(info.package.clone().unwrap_or_default())
        }
    };
    let mut found: BTreeMap<String, Vec<Use>> = BTreeMap::new();
    found.insert(PROJECT.to_string(), Vec::new());
    for package in &program.packages {
        found.insert(package.name.clone(), Vec::new());
    }
    for (index, _) in module.functions.iter().enumerate() {
        let root = FunctionId(index as u32);
        let Some(package) = owner(root) else {
            continue;
        };
        // A test file's needs are the project's tests', not its code's.
        if program.info(module.function(root).file).is_test {
            continue;
        }
        // Follow the package's own functions and the standard library's,
        // not another package's: that one's needs are its own.
        let reached = crate::reach::reachable_from(module, &[root], &|id| {
            owner(id).is_none_or(|p| p == package)
        });
        let function = module.function(root);
        let Some(def) = function.def else {
            continue;
        };
        let def = analysis.def(def);
        for (id, reached) in reached.iter().enumerate() {
            if !reached {
                continue;
            }
            let symbol = module.symbol(FunctionId(id as u32));
            for &capability in classify(symbol) {
                let uses = found.entry(package.clone()).or_default();
                if uses.iter().any(|u| u.capability == capability) {
                    continue;
                }
                uses.push(Use {
                    capability,
                    through: symbol
                        .trim_start_matches('@')
                        .splitn(3, '.')
                        .nth(2)
                        .unwrap_or(symbol)
                        .to_string(),
                    function: def.name.clone(),
                    file: def.file,
                    at: def.name_range.clone(),
                });
            }
        }
    }
    found
}

/// What `skate check` confirms about capabilities, against `config`: a
/// library's `capabilities` are exactly what its own code needs (E0714),
/// and each dependency, with everything it pulls in, needs no more than
/// it's allowed (E0715, or E0776 for a library read from its folder).
pub fn check(
    program: &Program,
    analysis: &Analysis,
    config: &skate_config::Config,
) -> Vec<Diagnostic> {
    let found = capabilities(program, analysis);
    let mut diagnostics = Vec::new();
    let names = |uses: &[Use]| -> Vec<&'static str> {
        let mut list: Vec<&'static str> = uses.iter().map(|u| u.capability).collect();
        list.sort();
        list
    };
    if let Some(package) = &config.package {
        let needed = names(&found[PROJECT]);
        let mut declared: Vec<&str> = package.capabilities.iter().map(String::as_str).collect();
        declared.sort();
        if needed != declared {
            let mut diagnostic = Diagnostic::error(
                "E0714",
                format!(
                    "`{}` declares `capabilities` [{}], and its code needs [{}]",
                    package.name,
                    declared.join(", "),
                    needed.join(", ")
                ),
            )
            .primary(package.span, "in `[package]`")
            .note("A library's `capabilities` tell the projects that use it what its code can do by itself, so they're checked against the code: they have to match exactly.");
            for used in &found[PROJECT] {
                diagnostic = diagnostic.secondary(
                    Span {
                        file: used.file,
                        start: used.at.start,
                        end: used.at.end,
                    },
                    format!("{} through `{}`", used.capability, used.through),
                );
            }
            let list = needed
                .iter()
                .map(|c| format!("'{c}'"))
                .collect::<Vec<_>>()
                .join(", ");
            diagnostics.push(diagnostic.help(format!("write `capabilities = [{list}]`")));
        }
    }
    for dependency in &config.dependencies {
        // Its own needs and those of everything it pulls in.
        let mut needed: BTreeMap<&'static str, (String, &Use)> = BTreeMap::new();
        let mut stack = vec![(dependency.name.clone(), dependency.name.clone())];
        let mut seen = Vec::new();
        while let Some((name, chain)) = stack.pop() {
            if seen.contains(&name) {
                continue;
            }
            seen.push(name.clone());
            for used in found.get(&name).map(Vec::as_slice).unwrap_or(&[]) {
                needed
                    .entry(used.capability)
                    .or_insert((chain.clone(), used));
            }
            if let Some(info) = program.package(&name) {
                for child in &info.dependencies {
                    stack.push((child.clone(), format!("{chain} → {child}")));
                }
            }
        }
        let missing: Vec<&'static str> = needed
            .keys()
            .copied()
            .filter(|c| !dependency.allow.iter().any(|a| a == c))
            .collect();
        if missing.is_empty() {
            continue;
        }
        let wanted: Vec<&'static str> = needed.keys().copied().collect();
        let mut diagnostic = match dependency.path() {
            // Read in place: it has no version, so what its code needs
            // is caught here, at every check, not at an upgrade.
            Some(_) => Diagnostic::error(
                "E0776",
                format!(
                    "`{}` needs {}, which this project doesn't allow it",
                    dependency.name,
                    missing.join(", ")
                ),
            )
            .primary(dependency.allow_span, "the line to change")
            .note("A library read from its folder is checked whenever this project is: what its code can do by itself, with everything it pulls in, has to fit its `allow`."),
            None => Diagnostic::error(
                "E0715",
                format!(
                    "`{}` needs {}, which it isn't allowed",
                    dependency.name,
                    missing.join(", ")
                ),
            )
            .primary(dependency.allow_span, "what it's allowed")
            .note("A dependency's `allow` covers it and every package it pulls in: what they can do by themselves has to fit inside it."),
        };
        for capability in &missing {
            let (chain, used) = &needed[capability];
            diagnostic = diagnostic.secondary(
                Span {
                    file: used.file,
                    start: used.at.start,
                    end: used.at.end,
                },
                format!("{chain}: {capability} through `{}`", used.through),
            );
        }
        let help = match dependency.path() {
            Some(path) => {
                let list = wanted
                    .iter()
                    .map(|c| format!("'{c}'"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "if it should, allow it here: `'{}' = {{ path = '{path}', allow = [{list}] }}`; otherwise take the call out of `{}`",
                    dependency.name, dependency.name
                )
            }
            None => format!(
                "allow it with `skate package add {} {} --allow {}`, or don't use it",
                dependency.name,
                dependency.source_argument(),
                wanted.join(",")
            ),
        };
        diagnostics.push(diagnostic.help(help));
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::classify;

    /// Compression takes bytes and gives bytes, reaching nothing outside
    /// the program, so a package using it stays pure. Pinned so a later
    /// prefix rule can't sweep it in; the crypto line beside it shows
    /// the assertion can fail.
    #[test]
    fn compression_needs_no_capability() {
        assert!(classify("@skate.compression.compress").is_empty());
        assert!(classify("@skate.compression.decompress").is_empty());
        assert_eq!(classify("@skate.crypto.hash"), ["crypto"]);
    }

    /// Printing reaches nothing a review of a package's grants should
    /// see, so it needs no capability; the log line beside it shows the
    /// assertion can fail.
    #[test]
    fn printing_needs_no_capability() {
        assert!(classify("@skate.io.print").is_empty());
        assert!(classify("@skate.io.Stdout.write").is_empty());
        assert_eq!(classify("@skate.log.log"), ["log"]);
    }

    /// Opening or removing a file by its path needs `files`; reading or
    /// writing one already open needs nothing, as using a `Database`
    /// the app configured doesn't.
    #[test]
    fn opening_a_file_needs_files() {
        for opening in [
            "@skate.io.FileReader.open",
            "@skate.io.FileWriter.open",
            "@skate.io.File.read",
            "@skate.io.File.write",
            "@skate.io.File.inspect",
            "@skate.io.File.createFolder",
            "@skate.io.File.move",
            "@skate.io.File.copy",
            "@skate.io.File.createTemporaryFolder",
            "@skate.io.File.list",
            "@skate.io.File.remove",
        ] {
            assert_eq!(classify(opening), ["files"], "{opening}");
        }
        assert!(classify("@skate.io.FileWriter.write").is_empty());
        assert!(classify("@skate.io.FileReader.read").is_empty());
    }

    /// The profile's name tells production from `skate test`, so a
    /// package reading it needs `environment`, as one reading a variable
    /// does.
    #[test]
    fn the_profile_name_needs_environment() {
        assert_eq!(classify("@skate.process.readProfileName"), ["environment"]);
        assert_eq!(
            classify("@skate.process.Environment.decode"),
            ["environment"]
        );
    }

    /// Making a client reaches the network; using one that was handed in
    /// doesn't, as opening a database does and querying one doesn't.
    #[test]
    fn making_an_http_client_needs_network() {
        assert_eq!(classify("@skate.http.HttpClient.configure"), ["network"]);
        assert!(classify("@skate.http.HttpClient.send").is_empty());
    }

    /// Naming a program needs `commands`; running one the app handed in
    /// doesn't, as sending through its client doesn't.
    #[test]
    fn configuring_a_command_needs_commands() {
        assert_eq!(classify("@skate.command.Command.configure"), ["commands"]);
        assert!(classify("@skate.command.Command.run").is_empty());
        assert!(super::NEEDS_NONE.contains(&"@skate.command.Command.run"));
    }

    /// A Redis server may be a socket, a file, so naming one needs
    /// `files` as well as `network`; building a command needs neither,
    /// nor does sending one, or taking a lock, on a server the app
    /// configured.
    #[test]
    fn configuring_redis_needs_network_and_files() {
        assert_eq!(
            classify("@skate.redis.Redis.configure"),
            ["network", "files"]
        );
        assert!(classify("@skate.redis.argument").is_empty());
        assert!(super::NEEDS_NONE.contains(&"@skate.redis.words"));
        assert!(!super::NEEDS_NONE.contains(&"@skate.redis.Redis.configure"));
        for sending in [
            "@skate.redis.Redis.connect",
            "@skate.redis.Redis.call",
            "@skate.redis.Redis.sendPipeline",
            "@skate.redis.sendNamedPipeline",
            "@skate.redis.Redis.lock",
        ] {
            assert!(classify(sending).is_empty(), "{sending}");
            assert!(super::NEEDS_NONE.contains(&sending), "{sending}");
        }
    }
}
