<?php

declare(strict_types=1);

namespace App\Core\Data;

use Closure;

/**
 * @template T
 */
final readonly class Page
{
    /**
     * @param  list<T>  $items
     */
    public function __construct(
        public array $items,
        public ?string $next,
    ) {}

    /**
     * @template U
     *
     * @param  array<array-key, mixed>  $data
     * @param  Closure(list<mixed>): list<U>  $map
     * @return self<U>
     */
    public static function fromArray(array $data, Closure $map): self
    {
        return new self($map(Json::list($data, 'items')), Json::nullableString($data, 'next', Json::CURSOR));
    }
}
