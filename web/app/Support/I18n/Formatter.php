<?php

declare(strict_types=1);

namespace App\Support\I18n;

use DateTimeInterface;
use IntlCalendar;
use IntlDateFormatter;
use IntlDatePatternGenerator;
use IntlException;
use NumberFormatter;
use ValueError;

final class Formatter
{
    private const STAMP = 'yyyy-MM-dd HH:mm';

    private const COMPACT = 'MMMd';

    /** @var array<string, NumberFormatter|false> */
    private static array $numbers = [];

    /** @var array<string, IntlDateFormatter|false> */
    private static array $dates = [];

    public static function number(int $value, string $locale): string
    {
        $formatter = self::numbers($locale, 0);
        $text = $formatter === false ? false : $formatter->format($value, NumberFormatter::TYPE_INT64);

        return is_string($text) ? $text : number_format($value, 0, '.', ',');
    }

    public static function decimal(float $value, string $locale, int $fraction): string
    {
        $fraction = max(0, min(3, $fraction));
        $value = is_finite($value) ? $value : 0.0;
        $formatter = self::numbers($locale, $fraction);
        $text = $formatter === false ? false : $formatter->format($value);

        return is_string($text) ? $text : number_format($value, $fraction, '.', ',');
    }

    public static function stamp(DateTimeInterface $time, string $locale): string
    {
        return self::date($locale, 'stamp', $time) ?? gmdate('Y-m-d H:i', $time->getTimestamp());
    }

    public static function compactDate(DateTimeInterface $time, string $locale): string
    {
        return self::date($locale, 'compact', $time) ?? gmdate('m-d', $time->getTimestamp());
    }

    private static function numbers(string $locale, int $fraction): NumberFormatter|false
    {
        $key = $locale.'|'.$fraction;
        if (! array_key_exists($key, self::$numbers)) {
            self::$numbers[$key] = self::numberFormatter($locale, $fraction);
        }

        return self::$numbers[$key];
    }

    private static function numberFormatter(string $locale, int $fraction): NumberFormatter|false
    {
        try {
            $formatter = new NumberFormatter(self::icu($locale), NumberFormatter::DECIMAL);
        } catch (IntlException|ValueError) {
            return false;
        }
        if (intl_is_failure($formatter->getErrorCode())) {
            return false;
        }
        $formatter->setAttribute(NumberFormatter::MIN_FRACTION_DIGITS, $fraction);
        $formatter->setAttribute(NumberFormatter::MAX_FRACTION_DIGITS, $fraction);
        $formatter->setAttribute(NumberFormatter::ROUNDING_MODE, NumberFormatter::ROUND_HALFUP);

        return $formatter;
    }

    private static function date(string $locale, string $kind, DateTimeInterface $time): ?string
    {
        $key = $locale.'|'.$kind;
        if (! array_key_exists($key, self::$dates)) {
            self::$dates[$key] = self::dateFormatter($locale, $kind);
        }
        $formatter = self::$dates[$key];
        $text = $formatter === false ? false : $formatter->format($time->getTimestamp());

        return is_string($text) && $text !== '' ? $text : null;
    }

    private static function dateFormatter(string $locale, string $kind): IntlDateFormatter|false
    {
        $icu = self::icu($locale);
        try {
            $pattern = self::STAMP;
            if ($kind === 'compact') {
                $best = (new IntlDatePatternGenerator($icu))->getBestPattern(self::COMPACT);
                $pattern = is_string($best) && $best !== '' ? $best : 'MM-dd';
            }
            $calendar = IntlCalendar::createInstance('UTC', $icu.'@calendar=gregorian');
            if ($calendar === null) {
                return false;
            }
            $formatter = new IntlDateFormatter($icu, IntlDateFormatter::NONE, IntlDateFormatter::NONE, 'UTC', $calendar, $pattern);
        } catch (IntlException|ValueError) {
            return false;
        }

        return intl_is_failure($formatter->getErrorCode()) ? false : $formatter;
    }

    private static function icu(string $locale): string
    {
        return str_replace('-', '_', $locale);
    }
}
