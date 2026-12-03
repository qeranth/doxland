<?php

declare(strict_types=1);

namespace App\Seal;

final readonly class Layout
{
    public function __construct(
        public int $id,
        public string $label,
        public string $table,
        public string $column,
        public bool $padded,
        public bool $text,
        public int $maxBytes,
    ) {
        foreach ([$label, $table, $column] as $name) {
            $length = mb_strlen($name, '8bit');
            if ($length < 1 || $length > 255) {
                throw SealFailure::refused();
            }
        }
        if ($id < 1 || $id > 0xFFFF || $maxBytes < 0 || $maxBytes > 0x7FFFFFFF - 64) {
            throw SealFailure::refused();
        }
    }

    public static function of(Purpose $purpose): self
    {
        return new self($purpose->value, $purpose->label(), $purpose->table(), $purpose->column(), $purpose->padded(), $purpose->isText(), $purpose->maxBytes());
    }
}
