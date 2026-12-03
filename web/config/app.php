<?php

declare(strict_types=1);

return [
    'name' => env('APP_NAME', 'doxland'),
    'env' => env('APP_ENV', 'production'),
    'debug' => env('APP_ENV', 'production') !== 'production' && (bool) env('APP_DEBUG', false),
    'url' => env('APP_URL', 'http://127.0.0.1:21080'),
    'timezone' => 'UTC',
    'locale' => env('APP_LOCALE', 'en'),
    'fallback_locale' => env('APP_FALLBACK_LOCALE', 'en'),
    'faker_locale' => 'en_US',
    'cipher' => 'AES-256-GCM',
    'key' => env('APP_KEY'),
    'previous_keys' => array_values(array_filter(explode(',', (string) env('APP_PREVIOUS_KEYS', '')))),
    'maintenance' => [
        'driver' => 'file',
    ],
];
