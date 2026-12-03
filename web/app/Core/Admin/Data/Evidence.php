<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class Evidence
{
    public function __construct(
        public ?int $line,
        public ?int $count,
        public string $text,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        if (array_key_exists('line', $data)) {
            return new self(Json::int($data, 'line', 1), null, Json::string($data, 'excerpt', null, 120));
        }
        if (array_key_exists('count', $data)) {
            return new self(null, Json::int($data, 'count', 0), Json::string($data, 'sample', null, 120));
        }

        throw CoreUnavailable::malformed('evidence');
    }
}
