<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Closure;

/**
 * @template T
 */
final readonly class PayPage
{
    /** @param list<T> $items */
    public function __construct(
        public array $items,
        public ?string $next,
    ) {}

    /**
     * @template U
     *
     * @param  Closure(Reader): U  $map
     * @return self<U>
     */
    public static function from(Reader $r, Closure $map, int $max = 100): self
    {
        $r->require(['items', 'next']);

        return new self(array_map($map, $r->objects('items', $max)), $r->nullableString('next', Reader::CURSOR, 200));
    }
}
