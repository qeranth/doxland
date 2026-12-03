<?php

declare(strict_types=1);

namespace App\Keyd;

use InvalidArgumentException;

final readonly class WrappedKey
{
    public const LENGTH = 81;

    public const MAGIC = 'DXW1';

    public function __construct(
        public int $domain,
        public string $ref,
        public string $wrapped,
    ) {
        if ($domain < 0 || $domain > 255 || preg_match(Domain::REF, $ref) !== 1 || ! self::wellFormed($wrapped)) {
            throw new InvalidArgumentException('Invalid wrapped key.');
        }
    }

    public static function wellFormed(string $wrapped): bool
    {
        return mb_strlen($wrapped, '8bit') === self::LENGTH
            && str_starts_with($wrapped, self::MAGIC."\x01")
            && self::generationOf($wrapped) >= 1;
    }

    public static function generationOf(string $wrapped): int
    {
        $unpacked = unpack('N', mb_substr($wrapped, 5, 4, '8bit'));

        return is_array($unpacked) && is_int($unpacked[1] ?? null) ? $unpacked[1] : 0;
    }

    public function generation(): int
    {
        return self::generationOf($this->wrapped);
    }

    public function cacheKey(): string
    {
        return chr($this->domain).chr(mb_strlen($this->ref, '8bit')).$this->ref.$this->wrapped;
    }
}
