<?php

declare(strict_types=1);

use App\Support\Logging\JsonLineFormatter;
use Monolog\Handler\NullHandler;
use Monolog\Handler\StreamHandler;

return [
    'default' => env('LOG_CHANNEL', 'stderr'),
    'deprecations' => [
        'channel' => 'discard',
        'trace' => false,
    ],
    'channels' => [
        'stderr' => [
            'driver' => 'monolog',
            'level' => env('LOG_LEVEL', 'info'),
            'handler' => StreamHandler::class,
            'formatter' => JsonLineFormatter::class,
            'with' => [
                'stream' => 'php://stderr',
            ],
        ],
        'discard' => [
            'driver' => 'monolog',
            'handler' => NullHandler::class,
        ],
    ],
];
