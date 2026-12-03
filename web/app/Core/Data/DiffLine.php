<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class DiffLine
{
    public const MAX_SEGMENTS = 64;

    public const MAX_CHARS = 2000;

    /**
     * @param  'eq'|'del'|'ins'  $kind
     * @param  list<array{0: 't'|'d'|'a', 1: string}>  $segments
     */
    public function __construct(
        public string $kind,
        public ?int $old,
        public ?int $new,
        public array $segments,
        public bool $cut,
    ) {}

    /** @param list<mixed> $item */
    public static function fromList(array $item): self
    {
        if (count($item) !== 5) {
            throw CoreUnavailable::malformed('line');
        }
        [$kind, $old, $new, $segments, $cut] = $item;
        $kind = match ($kind) {
            'eq' => 'eq',
            'del' => 'del',
            'ins' => 'ins',
            default => throw CoreUnavailable::malformed('line'),
        };
        $old = self::number($old);
        $new = self::number($new);
        $valid = match ($kind) {
            'eq' => $old !== null && $new !== null,
            'del' => $old !== null && $new === null,
            'ins' => $old === null && $new !== null,
        };
        if (! $valid || ! is_bool($cut) || ! is_array($segments) || ! array_is_list($segments) || count($segments) > self::MAX_SEGMENTS) {
            throw CoreUnavailable::malformed('line');
        }
        $parsed = [];
        $chars = 0;
        foreach ($segments as $segment) {
            if (! is_array($segment) || ! array_is_list($segment) || count($segment) !== 2) {
                throw CoreUnavailable::malformed('segment');
            }
            [$class, $text] = $segment;
            $class = match ($class) {
                't' => 't',
                'd' => $kind === 'del' ? 'd' : throw CoreUnavailable::malformed('segment'),
                'a' => $kind === 'ins' ? 'a' : throw CoreUnavailable::malformed('segment'),
                default => throw CoreUnavailable::malformed('segment'),
            };
            if (! is_string($text) || str_contains($text, "\n") || ! mb_check_encoding($text, 'UTF-8')) {
                throw CoreUnavailable::malformed('segment');
            }
            $chars += mb_strlen($text);
            if ($chars > self::MAX_CHARS) {
                throw CoreUnavailable::malformed('segment');
            }
            $parsed[] = [$class, $text];
        }

        return new self($kind, $old, $new, $parsed, $cut);
    }

    private static function number(mixed $value): ?int
    {
        if ($value === null) {
            return null;
        }
        if (! is_int($value) || $value < 1 || $value > DiffHunk::MAX_LINE_NUMBER) {
            throw CoreUnavailable::malformed('line');
        }

        return $value;
    }
}
