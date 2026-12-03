<?php

declare(strict_types=1);

return [
    'driver' => 'argon2id',
    'argon' => [
        'memory' => (int) env('ARGON_MEMORY', 65536),
        'time' => (int) env('ARGON_TIME', 3),
        'threads' => 1,
        'verify' => true,
    ],
    'rehash_on_login' => true,
];
