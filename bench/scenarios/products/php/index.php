<?php

declare(strict_types=1);

// The products page: query every row, map each to a Product and render
// them as an HTML table. Nothing is cached between requests.

final readonly class Product
{
    public function __construct(
        public int $id,
        public string $name,
        public string $category,
        public string $description,
        public float $price,
        public string $addedOn,
    ) {
    }
}

function e(string $value): string
{
    return htmlspecialchars($value, ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML5, 'UTF-8');
}

$db = new PDO('sqlite:' . getenv('BENCH_DB'), options: [
    PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
    PDO::SQLITE_ATTR_OPEN_FLAGS => PDO::SQLITE_OPEN_READONLY,
]);
$statement = $db->query(
    'SELECT id, name, category, description, price, added_on FROM products ORDER BY id'
);

$products = [];
foreach ($statement->fetchAll(PDO::FETCH_ASSOC) as $row) {
    $products[] = new Product(
        id: (int) $row['id'],
        name: $row['name'],
        category: $row['category'],
        description: $row['description'],
        price: (float) $row['price'],
        addedOn: $row['added_on'],
    );
}

header('Content-Type: text/html; charset=utf-8');
?>
<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Products</title>
</head>
<body>
<h1>Products</h1>
<table>
<thead>
<tr><th>ID</th><th>Name</th><th>Category</th><th>Description</th><th>Price</th><th>Added</th></tr>
</thead>
<tbody>
<?php foreach ($products as $p): ?>
<tr><td><?= e((string) $p->id) ?></td><td><?= e($p->name) ?></td><td><?= e($p->category) ?></td><td><?= e($p->description) ?></td><td><?= e(number_format($p->price, 2, '.', '')) ?></td><td><?= e($p->addedOn) ?></td></tr>
<?php endforeach ?>
</tbody>
</table>
<p><?= count($products) ?> products</p>
</body>
</html>
