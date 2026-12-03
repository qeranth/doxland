<?php

declare(strict_types=1);

namespace App\View;

use Carbon\CarbonImmutable;
use Illuminate\Support\HtmlString;
use IntlCalendar;
use IntlDateFormatter;
use IntlDatePatternGenerator;
use IntlException;
use ValueError;

final class When
{
    public const JUST_NOW = 45;

    public const MINUTES = 45 * 60;

    public const HOURS = 22 * 3600;

    public const YESTERDAY = 48 * 3600;

    public const DAYS = 7 * 86400;

    public const FUTURE_DAYS = 30 * 86400;

    /** @var array<string, IntlDateFormatter|false> */
    private static array $formatters = [];

    public static function html(CarbonImmutable $at, bool $future = false, bool $focusable = false, ?CarbonImmutable $now = null): HtmlString
    {
        $now ??= CarbonImmutable::now();
        $ahead = $at->getTimestamp() > $now->getTimestamp() || ($future && $at->getTimestamp() === $now->getTimestamp());

        return new HtmlString('<time datetime="'.Format::iso($at).'" title="'.e(self::exact($at)).'" data-when="'.($ahead ? 'future' : 'past').'"'.($focusable ? ' tabindex="0"' : '').'><span class="when">'.e(self::relative($at, $future, $now)).'</span></time>');
    }

    public static function relative(CarbonImmutable $at, bool $future = false, ?CarbonImmutable $now = null): string
    {
        $now ??= CarbonImmutable::now();
        $delta = $at->getTimestamp() - $now->getTimestamp();
        if ($delta > 0 || ($future && $delta === 0)) {
            return self::ahead($at, $now, max(0, $delta));
        }

        return self::ago($at, $now, -$delta);
    }

    public static function exact(CarbonImmutable $at): string
    {
        $utc = $at->utc();

        return Text::get('common.when.exact', [
            'date' => self::pattern('medium', $utc) ?? $utc->format('Y-m-d'),
            'time' => $utc->format('H:i'),
        ]);
    }

    public static function date(CarbonImmutable $at, ?CarbonImmutable $now = null): string
    {
        $now ??= CarbonImmutable::now();
        $utc = $at->utc();
        $kind = $utc->year === $now->utc()->year ? 'MMMd' : 'yMMMd';

        return self::pattern($kind, $utc) ?? $utc->format('Y-m-d');
    }

    public static function month(CarbonImmutable $at): string
    {
        $utc = $at->utc();

        return self::pattern('LLL', $utc) ?? $utc->format('m');
    }

    private static function ago(CarbonImmutable $at, CarbonImmutable $now, int $seconds): string
    {
        return match (true) {
            $seconds < self::JUST_NOW => Text::get('common.when.just_now'),
            $seconds < self::MINUTES => self::count('common.when.minutes_ago', max(1, intdiv($seconds + 30, 60))),
            $seconds < self::HOURS => self::count('common.when.hours_ago', max(1, intdiv($seconds + 1800, 3600))),
            $seconds < self::YESTERDAY => Text::get('common.when.yesterday'),
            $seconds < self::DAYS => self::count('common.when.days_ago', max(2, intdiv($seconds, 86400))),
            default => self::date($at, $now),
        };
    }

    private static function ahead(CarbonImmutable $at, CarbonImmutable $now, int $seconds): string
    {
        return match (true) {
            $seconds < self::MINUTES => self::count('common.when.in_minutes', max(1, intdiv($seconds + 30, 60))),
            $seconds < self::HOURS => self::count('common.when.in_hours', max(1, intdiv($seconds + 1800, 3600))),
            $seconds <= self::FUTURE_DAYS => self::count('common.when.in_days', max(1, intdiv($seconds + 43200, 86400))),
            default => self::date($at, $now),
        };
    }

    private static function count(string $key, int $count): string
    {
        return Text::choice($key, $count, ['count' => Format::number($count)]);
    }

    private static function pattern(string $kind, CarbonImmutable $utc): ?string
    {
        $locale = app()->getLocale();
        $key = $locale.'|'.$kind;
        if (! array_key_exists($key, self::$formatters)) {
            self::$formatters[$key] = self::formatter(str_replace('-', '_', $locale), $kind);
        }
        $formatter = self::$formatters[$key];
        $text = $formatter === false ? false : $formatter->format($utc->getTimestamp());

        return is_string($text) && $text !== '' ? $text : null;
    }

    private static function formatter(string $icu, string $kind): IntlDateFormatter|false
    {
        try {
            $calendar = IntlCalendar::createInstance('UTC', $icu.'@calendar=gregorian');
            if ($calendar === null) {
                return false;
            }
            if ($kind === 'medium') {
                $formatter = new IntlDateFormatter($icu, IntlDateFormatter::MEDIUM, IntlDateFormatter::NONE, 'UTC', $calendar);
            } elseif ($kind === 'LLL') {
                $formatter = new IntlDateFormatter($icu, IntlDateFormatter::NONE, IntlDateFormatter::NONE, 'UTC', $calendar, 'LLL');
            } else {
                $pattern = (new IntlDatePatternGenerator($icu))->getBestPattern($kind);
                if (! is_string($pattern) || $pattern === '') {
                    return false;
                }
                $formatter = new IntlDateFormatter($icu, IntlDateFormatter::NONE, IntlDateFormatter::NONE, 'UTC', $calendar, $pattern);
            }
        } catch (IntlException|ValueError) {
            return false;
        }

        return intl_is_failure($formatter->getErrorCode()) ? false : $formatter;
    }
}
