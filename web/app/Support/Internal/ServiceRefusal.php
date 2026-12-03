<?php

declare(strict_types=1);

namespace App\Support\Internal;

use RuntimeException;

final class ServiceRefusal extends RuntimeException
{
    /** @param array<string, list<string>> $fields */
    public function __construct(
        public readonly string $service,
        public readonly int $status,
        public readonly string $error,
        public readonly array $fields = [],
        public readonly ?int $retryAfter = null,
    ) {
        parent::__construct($service.' refused the request ('.$error.').');
    }

    public function is(string ...$codes): bool
    {
        return in_array($this->error, $codes, true);
    }
}
