<?php

declare(strict_types=1);

namespace App\Support;

use UnexpectedValueException;

final class Typed
{
    /**
     * @template T of object
     *
     * @param  class-string<T>  $class
     * @return T
     */
    public static function of(mixed $value, string $class): object
    {
        if (! $value instanceof $class) {
            throw new UnexpectedValueException('A concurrent result has the wrong type.');
        }

        return $value;
    }

    /**
     * @template T of object
     *
     * @param  class-string<T>  $class
     * @return T|null
     */
    public static function nullable(mixed $value, string $class): ?object
    {
        return $value === null ? null : self::of($value, $class);
    }

    /**
     * @template T of object
     *
     * @param  class-string<T>  $class
     * @return list<T>
     */
    public static function listOf(mixed $value, string $class): array
    {
        if (! is_array($value) || ! array_is_list($value)) {
            throw new UnexpectedValueException('A concurrent result has the wrong type.');
        }

        return array_map(static fn (mixed $item): object => self::of($item, $class), $value);
    }
}
