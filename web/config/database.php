<?php

declare(strict_types=1);

$redisConnection = static fn (string $database): array => [
    'host' => env('REDIS_HOST', '127.0.0.1'),
    'port' => (int) env('REDIS_PORT', 21379),
    'username' => env('REDIS_USERNAME', 'web'),
    'password' => env('REDIS_PASSWORD'),
    'database' => (int) $database,
    'timeout' => 0.5,
    'read_write_timeout' => 0.5,
];

return [
    'default' => 'pgsql',
    'connections' => [
        'pgsql' => [
            'driver' => 'pgsql',
            'host' => env('DB_HOST', '127.0.0.1'),
            'port' => (int) env('DB_PORT', 21432),
            'database' => env('DB_DATABASE', 'doxland'),
            'username' => env('DB_USERNAME', 'doxland_web'),
            'password' => env('DB_PASSWORD'),
            'charset' => 'utf8',
            'prefix' => '',
            'prefix_indexes' => true,
            'search_path' => env('DB_SEARCH_PATH', 'web'),
            'sslmode' => env('DB_SSLMODE', 'prefer'),
            'application_name' => 'doxland-web',
            'server_options' => [
                'statement_timeout' => '10s',
                'lock_timeout' => '3s',
                'idle_in_transaction_session_timeout' => '30s',
            ],
            'options' => [
                PDO::ATTR_TIMEOUT => 2,
                PDO::ATTR_PERSISTENT => env('DOXLAND_DB_PERSISTENT', 'on') === 'on',
            ],
        ],
    ],
    'migrations' => [
        'table' => 'migrations',
        'update_date_on_publish' => true,
    ],
    'redis' => [
        'client' => 'predis',
        'options' => [
            'cluster' => 'redis',
            'prefix' => env('REDIS_PREFIX', 'doxland:web:'),
        ],
        'default' => $redisConnection((string) env('REDIS_DB', '0')),
        'cache' => $redisConnection((string) env('REDIS_CACHE_DB', '0')),
    ],
];
