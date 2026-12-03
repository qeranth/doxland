<?php

declare(strict_types=1);

$secure = (bool) env('SESSION_SECURE_COOKIE', true);

return [
    'driver' => env('SESSION_DRIVER', 'redis'),
    'lifetime' => (int) env('SESSION_LIFETIME', 120),
    'expire_on_close' => true,
    'encrypt' => false,
    'connection' => 'default',
    'store' => null,
    'lottery' => [2, 100],
    'cookie' => $secure ? '__Host-doxland_session' : 'doxland_session',
    'path' => '/',
    'domain' => null,
    'secure' => $secure,
    'http_only' => true,
    'same_site' => 'lax',
    'partitioned' => false,
    'serialization' => 'json',
];
