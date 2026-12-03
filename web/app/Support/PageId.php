<?php

declare(strict_types=1);

namespace App\Support;

final class PageId
{
    public const HEADER = 'X-Doxland-Page';

    public const PATTERN = '/\A[A-Za-z0-9_-]{22}(?:\.p)?\z/';

    public const PREFETCH_SUFFIX = '.p';

    private ?string $value = null;

    public function start(bool $prefetch = false): string
    {
        $id = rtrim(strtr(base64_encode(random_bytes(16)), '+/', '-_'), '=');

        return $this->value = $prefetch ? $id.self::PREFETCH_SUFFIX : $id;
    }

    public function stop(): void
    {
        $this->value = null;
    }

    public function value(): ?string
    {
        return $this->value;
    }

    public function prefetch(): bool
    {
        return $this->value !== null && str_ends_with($this->value, self::PREFETCH_SUFFIX);
    }
}
