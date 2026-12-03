<?php

declare(strict_types=1);

$public = realpath((string) ($_SERVER['DOCUMENT_ROOT'] ?? ''));
if ($public === false) {
    http_response_code(500);

    return true;
}

$path = parse_url((string) ($_SERVER['REQUEST_URI'] ?? '/'), PHP_URL_PATH);
$path = is_string($path) ? rawurldecode($path) : '/';

if ($path !== '/' && ! str_ends_with(strtolower($path), '.php')) {
    $file = realpath($public.$path);
    if ($file !== false && str_starts_with($file, $public.DIRECTORY_SEPARATOR) && is_file($file)) {
        return false;
    }
}

require $public.'/index.php';
