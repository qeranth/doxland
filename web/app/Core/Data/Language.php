<?php

declare(strict_types=1);

namespace App\Core\Data;

final readonly class Language
{
    public function __construct(
        public string $id,
        public string $name,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            id: Json::string($data, 'id', '/\A[a-z0-9]{1,16}\z/'),
            name: Json::string($data, 'name', null, 64),
        );
    }
}
