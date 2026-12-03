<?php

declare(strict_types=1);

namespace App\Core;

final readonly class CoreImage
{
    /** @param 'image/jpeg'|'image/webp'|null $type */
    public function __construct(
        public int $status,
        public ?string $type,
        public string $bytes,
    ) {}

    public function ok(): bool
    {
        return $this->status === 200 && $this->type !== null && $this->bytes !== '';
    }
}
