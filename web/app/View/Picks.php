<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\PasteMeta;
use App\Core\Data\PhotoSet;
use App\Core\Data\Pick;
use Carbon\CarbonImmutable;
use Throwable;

final class Picks
{
    public const DAY = Pick::DAY;

    public static function paste(mixed $pick): ?PasteMeta
    {
        $paste = data_get($pick, 'paste');

        return $paste instanceof PasteMeta ? $paste : null;
    }

    public static function day(mixed $value): ?CarbonImmutable
    {
        if ($value instanceof CarbonImmutable) {
            return $value->utc()->startOfDay();
        }
        if (! is_string($value) || preg_match(self::DAY, $value) !== 1) {
            return null;
        }
        try {
            $day = CarbonImmutable::createFromFormat('!Y-m-d', $value, 'UTC');
        } catch (Throwable) {
            return null;
        }

        return $day instanceof CarbonImmutable && $day->format('Y-m-d') === $value ? $day : null;
    }

    public static function key(mixed $value): ?string
    {
        return self::day($value)?->format('Y-m-d');
    }

    /** @return list<string> */
    public static function head(mixed $pick): array
    {
        $head = data_get($pick, 'head');
        if (! is_array($head)) {
            return [];
        }

        return array_map(static fn (string $line): string => mb_substr(mb_scrub($line, 'UTF-8'), 0, Pick::MAX_LINE_CHARS), array_slice(array_values(array_filter($head, is_string(...))), 0, Pick::MAX_HEAD));
    }

    /** @return array{src: string, w: int, h: int, alt: string}|null */
    public static function photo(mixed $pick): ?array
    {
        $photo = data_get($pick, 'photo');
        $serve = data_get($photo, 'serve');
        $w = data_get($photo, 'w');
        $h = data_get($photo, 'h');
        $alt = data_get($photo, 'alt');
        if (! is_string($serve) || preg_match(PhotoSet::SERVE, $serve) !== 1) {
            return null;
        }

        return [
            'src' => '/i/'.$serve.'/medium',
            'w' => is_int($w) && $w > 0 ? $w : 0,
            'h' => is_int($h) && $h > 0 ? $h : 0,
            'alt' => is_string($alt) ? $alt : '',
        ];
    }

    public static function removed(mixed $pick): bool
    {
        return data_get($pick, 'state') === 'removed';
    }
}
