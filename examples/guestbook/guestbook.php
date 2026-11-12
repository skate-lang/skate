<?php
// The guestbook in PHP, as a small app without a framework would usually
// be written: one front controller, PDO for SQLite, htmlspecialchars for
// escaping, PHP's own sessions for the signer's name. For comparison with
// src/index.sk8.
//
// PHP keeps sessions in files on the server, under the identifier in the
// PHPSESSID cookie; session_start() locks the file until the request
// ends, so every page that reads one waits for any other using it.
//
//   php -S 127.0.0.1:8080 guestbook.php

declare(strict_types=1);

// A client's mistake: a status, and the issues as [pointer, detail].
final class HttpError extends RuntimeException
{
    public function __construct(
        public readonly int $status,
        string $message,
        public readonly array $issues = [],
    ) {
        parent::__construct($message);
    }
}

function db(): PDO
{
    static $pdo = null;
    if ($pdo === null) {
        $pdo = new PDO('sqlite:' . __DIR__ . '/guestbook.sqlite', options: [
            PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
            PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC,
        ]);
        $pdo->exec(
            'CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY,
                title TEXT NOT NULL,
                body TEXT NOT NULL
            )'
        );
    }
    return $pdo;
}

function e(string $text): string
{
    return htmlspecialchars($text, ENT_QUOTES | ENT_HTML5, 'UTF-8');
}

function layout(string $title, string $content): void
{
    header('Content-Type: text/html; charset=utf-8');
    ?>
<!DOCTYPE html>
<html lang="en">
<head><meta charset="utf-8"><title><?= e($title) ?></title><link rel="stylesheet" href="/site.css"></head>
<body>
    <h1><?= e($title) ?></h1>
    <?= $content ?>
</body>
</html>
    <?php
}

// Starts the visitor's session only if their browser sent its cookie,
// so a page that only reads starts none. The cookie settings are given
// here, as php.ini's defaults are neither HttpOnly nor SameSite;
// `secure` stays off for plain HTTP, and belongs on behind HTTPS.
function startSession(bool $create): bool
{
    if (!$create && !isset($_COOKIE[session_name()])) {
        return false;
    }
    return session_start([
        'cookie_httponly' => true,
        'cookie_samesite' => 'Lax',
        'cookie_secure' => false,
        'use_strict_mode' => true,
    ]);
}

function home(): void
{
    $entries = db()->query('SELECT id, title, body FROM entries ORDER BY id DESC')->fetchAll();
    $visitor = startSession(false) ? ($_SESSION['name'] ?? null) : null;
    session_write_close();
    ob_start();
    ?>
<?php if ($visitor !== null): ?><p>Welcome back, <?= e($visitor) ?>!</p><?php endif ?>
    <form method="post" action="/entries">
        <label>Your name <input name="name" value="<?= e($visitor ?? '') ?>"></label>
        <label>Title <input name="title" required></label>
        <label>Message <textarea name="body" required></textarea></label>
        <button type="submit">Sign</button>
    </form>
    <?php if ($entries === []): ?>
    <p>Nobody has signed yet.</p>
    <?php else: ?>
    <ul><?php foreach ($entries as $entry): ?><li><a href="/entries/<?= $entry['id'] ?>"><?= e($entry['title']) ?></a></li><?php endforeach ?></ul>
    <?php endif ?>
    <?php
    layout('Guestbook', ob_get_clean());
}

function entry(int $id): void
{
    $find = db()->prepare('SELECT id, title, body FROM entries WHERE id = ?');
    $find->execute([$id]);
    $entry = $find->fetch() ?: throw new HttpError(404, "no entry $id");
    layout($entry['title'], '<p>' . e($entry['body']) . '</p>
    <p><a href="/">Back to the guestbook</a></p>');
}

// The body, read as a form or as JSON, with every issue at once.
function readEntry(bool $fromForm): array
{
    if ($fromForm) {
        $body = $_POST;
    } elseif (isJson()) {
        try {
            $body = json_decode(file_get_contents('php://input'), true, flags: JSON_THROW_ON_ERROR);
        } catch (JsonException $error) {
            throw new HttpError(400, 'invalid JSON: ' . $error->getMessage());
        }
    } else {
        $type = $_SERVER['CONTENT_TYPE'] ?? '';
        throw new HttpError(415, "the request's body should be a form or JSON, but its content type is `$type`");
    }
    $issues = [];
    foreach (['title', 'body'] as $field) {
        if (!is_string($body[$field] ?? null)) {
            $issues[] = ["/$field", "should be `string`, but it's missing"];
        }
    }
    if ($issues === []) {
        foreach (['title', 'body'] as $field) {
            if (trim($body[$field]) === '') {
                $issues[] = ["/$field", "can't be empty"];
            }
        }
    }
    if ($issues !== []) {
        $detail = implode('; ', array_map(fn ($issue) => "`$issue[0]` $issue[1]", $issues));
        throw new HttpError(422, $detail, $issues);
    }
    return $body;
}

function sign(): void
{
    $fromForm = mediaType() === 'application/x-www-form-urlencoded';
    $entry = readEntry($fromForm);
    $insert = db()->prepare('INSERT INTO entries (title, body) VALUES (?, ?) RETURNING id, title, body');
    $insert->execute([trim($entry['title']), $entry['body']]);
    $signed = $insert->fetch();
    $signed['id'] = (int) $signed['id'];

    $name = is_string($entry['name'] ?? null) ? trim($entry['name']) : '';
    if ($name !== '' && startSession(true)) {
        $_SESSION['name'] = $name;
        session_write_close();
    }

    if ($fromForm) {
        http_response_code(303);
        header('Location: /');
        return;
    }
    http_response_code(201);
    header('Content-Type: application/json');
    echo json_encode($signed, JSON_THROW_ON_ERROR);
}

// A page that exists, asked for with another method: a 405, with the
// methods it does answer in `Allow`.
function notAllowed(string $allow): never
{
    header("Allow: $allow");
    throw new HttpError(405, "this page answers $allow");
}

function mediaType(): string
{
    return strtolower(trim(explode(';', $_SERVER['CONTENT_TYPE'] ?? '')[0]));
}

function isJson(): bool
{
    return mediaType() === 'application/json' || str_ends_with(mediaType(), '+json');
}

// A client's mistake gets its status: RFC 9457 problem details for a
// JSON client, plain text for anyone else.
function refuse(HttpError $error): void
{
    http_response_code($error->status);
    if (!isJson()) {
        header('Content-Type: text/plain; charset=utf-8');
        echo $error->getMessage();
        return;
    }
    $problem = [
        'title' => [400 => 'Bad Request', 404 => 'Not Found', 405 => 'Method Not Allowed', 415 => 'Unsupported Media Type', 422 => 'Unprocessable Content'][$error->status],
        'status' => $error->status,
        'detail' => $error->getMessage(),
    ];
    if ($error->issues !== []) {
        $problem['errors'] = array_map(fn ($issue) => ['pointer' => $issue[0], 'detail' => $issue[1]], $error->issues);
    }
    header('Content-Type: application/problem+json');
    echo json_encode($problem, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES);
}

// The stylesheet, with an ETag from its contents: a browser that already
// has this version is answered 304 with no body.
function stylesheet(): void
{
    $css = file_get_contents(__DIR__ . '/assets/site.css');
    $tag = '"' . substr(hash('sha256', $css), 0, 32) . '"';
    header("ETag: $tag");
    header('Cache-Control: no-cache');
    header('X-Content-Type-Options: nosniff');
    $held = array_map(fn ($t) => preg_replace('#^W/#', '', trim($t)), explode(',', $_SERVER['HTTP_IF_NONE_MATCH'] ?? ''));
    if (in_array($tag, $held, true) || in_array('*', $held, true)) {
        http_response_code(304);
        return;
    }
    header('Content-Type: text/css; charset=utf-8');
    echo $css;
}

$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
$method = $_SERVER['REQUEST_METHOD'];

try {
    match (true) {
        $path === '/' && $method === 'GET' => home(),
        (bool) preg_match('#^/entries/(0|[1-9][0-9]*)$#', $path, $id) && $method === 'GET' => entry((int) $id[1]),
        $path === '/entries' && $method === 'POST' => sign(),
        $path === '/entries' => notAllowed('POST'),
        $path === '/site.css' && ($method === 'GET' || $method === 'HEAD') => stylesheet(),
        $path === '/site.css' => notAllowed('GET, HEAD'),
        default => throw new HttpError(404, "no page at $path"),
    };
} catch (HttpError $error) {
    refuse($error);
} catch (Throwable $error) {
    // Anything else is the server's: a bare 500, so no details leak.
    error_log((string) $error);
    http_response_code(500);
}
