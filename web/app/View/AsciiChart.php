<?php

declare(strict_types=1);

namespace App\View;

use Closure;
use InvalidArgumentException;

final class AsciiChart
{
    public const ROWS = 10;

    public const MAX_COLUMNS = 60;

    public const COLUMN_WIDTH = 2;

    public const TICK_EVERY = 5;

    public const BAR_COLUMNS = 40;

    public const MAX_LABEL = 8;

    private const STEPS = [1, 2, 5];

    /**
     * @param  list<int>  $values
     * @param  array<int, string>  $ticks
     * @param  Closure(int): string  $digits
     */
    public static function columns(array $values, array $ticks, Closure $digits): string
    {
        $count = count($values);
        if ($count === 0 || $count > self::MAX_COLUMNS) {
            throw new InvalidArgumentException('a column chart needs 1 to '.self::MAX_COLUMNS.' values');
        }
        $values = array_map(static fn (int $value): int => max(0, $value), $values);
        $top = self::scale(max($values));
        $heights = array_map(static fn (int $value): int => self::height($value, $top), $values);
        $labels = [self::ROWS => $digits($top), (int) (self::ROWS / 2) => $digits(intdiv($top, 2)), 0 => $digits(0)];
        foreach ($labels as $row => $label) {
            $labels[$row] = self::label($label);
        }
        $gutter = max(array_map(static fn (string $label): int => mb_strlen($label, 'UTF-8'), $labels));
        $lines = [];
        for ($row = self::ROWS; $row >= 1; $row--) {
            $line = self::pad($labels[$row] ?? '', $gutter).' |';
            foreach ($heights as $height) {
                $line .= str_repeat(' ', self::COLUMN_WIDTH - 1).($height >= $row ? '#' : ' ');
            }
            $lines[] = rtrim($line);
        }
        $axis = self::pad($labels[0], $gutter).' +';
        $under = str_repeat(' ', $gutter + 2);
        $cursor = 0;
        for ($index = 0; $index < $count; $index++) {
            $tick = array_key_exists($index, $ticks);
            $axis .= str_repeat('-', self::COLUMN_WIDTH - 1).($tick ? '+' : '-');
            if ($tick) {
                $text = self::label($ticks[$index]);
                $start = $index * self::COLUMN_WIDTH + self::COLUMN_WIDTH - 1;
                if ($start >= $cursor) {
                    $under .= str_repeat(' ', $start - $cursor).$text;
                    $cursor = $start + mb_strlen($text, 'UTF-8');
                }
            }
        }
        $lines[] = $axis;
        if (trim($under) !== '') {
            $lines[] = rtrim($under);
        }

        return implode("\n", $lines);
    }

    /**
     * @param  list<string>  $labels
     * @return array<int, string>
     */
    public static function ticks(array $labels): array
    {
        $ticks = [];
        foreach ($labels as $index => $label) {
            if ($index % self::TICK_EVERY === 0) {
                $ticks[$index] = $label;
            }
        }

        return $ticks;
    }

    public static function scale(int $peak): int
    {
        $peak = max(0, $peak);
        if ($peak <= self::ROWS) {
            return self::ROWS;
        }
        $magnitude = 1;
        while ($magnitude <= intdiv(PHP_INT_MAX, 10) && $magnitude * 10 * self::ROWS <= $peak) {
            $magnitude *= 10;
        }
        while (true) {
            foreach (self::STEPS as $step) {
                if ($magnitude > intdiv(PHP_INT_MAX, $step * self::ROWS)) {
                    return PHP_INT_MAX;
                }
                $top = $step * $magnitude * self::ROWS;
                if ($top >= $peak) {
                    return $top;
                }
            }
            if ($magnitude > intdiv(PHP_INT_MAX, 10)) {
                return PHP_INT_MAX;
            }
            $magnitude *= 10;
        }
    }

    public static function height(int $value, int $top): int
    {
        if ($value <= 0 || $top <= 0) {
            return 0;
        }
        if ($value >= $top) {
            return self::ROWS;
        }

        return max(1, min(self::ROWS, (int) round($value / $top * self::ROWS)));
    }

    public static function fill(int $value, int $peak, int $width = self::BAR_COLUMNS): int
    {
        $width = max(1, min(self::BAR_COLUMNS, $width));
        if ($value <= 0 || $peak <= 0) {
            return 0;
        }

        return max(1, min($width, (int) round(min($value, $peak) / $peak * $width)));
    }

    /** @return array{0: string, 1: string} */
    public static function bar(int $value, int $peak, int $width = self::BAR_COLUMNS): array
    {
        $width = max(1, min(self::BAR_COLUMNS, $width));
        $fill = self::fill($value, $peak, $width);

        return [str_repeat('#', $fill), str_repeat('.', $width - $fill)];
    }

    private static function label(string $text): string
    {
        $text = preg_replace('/[^\p{Nd}\-]/u', '', $text) ?? '';

        return mb_substr($text, 0, self::MAX_LABEL, 'UTF-8');
    }

    private static function pad(string $text, int $width): string
    {
        return str_repeat(' ', max(0, $width - mb_strlen($text, 'UTF-8'))).$text;
    }
}
