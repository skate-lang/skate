<?php
// The guestbook in PHP, as a small app without a framework would usually
// be written: one front controller, PDO for SQLite, htmlspecialchars for
// escaping. For comparison with src/index.sk8; not run or tested.
//
//   php -S 127.0.0.1:8080 guestbook.php

declare(strict_types=1);

final class HttpError extends RuntimeException
{
    public function __construct(public readonly int $status, string $message)
    {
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
                name TEXT NOT NULL,
                message TEXT NOT NULL
            )'
        );
    }
    return $pdo;
}

function e(string $text): string
{
    return htmlspecialchars($text, ENT_QUOTES | ENT_HTML5, 'UTF-8');
}

function home(): void
{
    $entries = db()->query('SELECT id, name, message FROM entries ORDER BY id DESC')->fetchAll();
    header('Content-Type: text/html; charset=utf-8');
    ?>
<!DOCTYPE html>
<html lang="en">
<head><meta charset="utf-8"><title>Guestbook</title></head>
<body>
    <h1>Guestbook</h1>
    <?php if ($entries === []): ?>
    <p>Nobody has signed yet.</p>
    <?php else: ?>
    <ul><?php foreach ($entries as $entry): ?><li><strong><?= e($entry['name']) ?></strong>: <?= e($entry['message']) ?></li><?php endforeach ?></ul>
    <?php endif ?>
</body>
</html>
    <?php
}

function sign(): void
{
    $type = $_SERVER['CONTENT_TYPE'] ?? '';
    $essence = strtolower(trim(explode(';', $type)[0]));
    if ($essence !== 'application/json' && !str_ends_with($essence, '+json')) {
        throw new HttpError(415, $type === ''
            ? "the request's body should be `application/json`, but it has no content type"
            : "the request's body should be `application/json`, but its content type is `$type`");
    }
    try {
        $body = json_decode(file_get_contents('php://input'), true, flags: JSON_THROW_ON_ERROR);
    } catch (JsonException $error) {
        throw new HttpError(400, 'invalid JSON: ' . $error->getMessage());
    }

    // A missing field or a value that isn't text: a 500, as in the Skate
    // version.
    $name = $body['name'] ?? null;
    $message = $body['message'] ?? null;
    if (!is_string($name) || !is_string($message)) {
        throw new UnexpectedValueException('the body should have a `name` and a `message`');
    }
    foreach (['name' => $name, 'message' => $message] as $field => $value) {
        if (trim($value) === '') {
            throw new HttpError(422, "`$field` can't be empty");
        }
    }

    $insert = db()->prepare(
        'INSERT INTO entries (name, message) VALUES (?, ?) RETURNING id, name, message'
    );
    $insert->execute([trim($name), $message]);
    $signed = $insert->fetch();
    $signed['id'] = (int) $signed['id'];

    http_response_code(201);
    header('Content-Type: application/json');
    echo json_encode($signed, JSON_THROW_ON_ERROR);
}

$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
$method = $_SERVER['REQUEST_METHOD'];

try {
    match ($path) {
        '/' => home(),
        '/entries' => $method === 'POST' ? sign() : http_response_code(405),
        default => http_response_code(404),
    };
} catch (HttpError $error) {
    // A client's mistake: its status and the message.
    http_response_code($error->status);
    header('Content-Type: text/plain; charset=utf-8');
    echo $error->getMessage();
} catch (Throwable $error) {
    // Anything else is the server's: a bare 500, so no details leak.
    error_log((string) $error);
    http_response_code(500);
}
