<?php

declare(strict_types=1);

namespace App\View;

use App\Pay\Data\Chains;
use App\Support\I18n\Formatter;
use App\Support\I18n\Locales;
use IntlChar;
use IntlException;
use NumberFormatter;
use ValueError;

final class Money
{
    /** @var array<string, array{formatter: NumberFormatter, separator: string, zero: int}|false> */
    private static array $formatters = [];

    public static function usd(int $cents): string
    {
        $negative = $cents < 0;
        $magnitude = $negative ? self::magnitude($cents) : $cents;
        $dollars = intdiv($magnitude, 100);
        $rest = $magnitude % 100;
        $locale = app()->getLocale();
        $text = self::localized($locale, $dollars, $rest, $negative);
        if ($text !== null && str_contains($text, 'US$') && (app(Locales::class)->find($locale)?->isRtl() ?? false)) {
            $text = str_replace('US$', "US$\u{200E}", $text);
        }

        return $text ?? ($negative ? '-' : '').'$'.number_format($dollars, 0, '.', ',').'.'.sprintf('%02d', $rest);
    }

    public static function signedUsd(int $cents): string
    {
        return $cents > 0 ? '+'.self::usd($cents) : self::usd($cents);
    }

    public static function stars(int $stars): string
    {
        return Text::choice('public.ranks.stars', $stars, ['count' => Formatter::number($stars, app()->getLocale())]);
    }

    public static function ref(string $ref): string
    {
        return preg_match(Chains::REF, $ref) === 1 ? implode('-', mb_str_split($ref, 4)) : $ref;
    }

    public static function amountText(string $amount): string
    {
        return preg_match(Chains::AMOUNT_TEXT, $amount) === 1 ? $amount : '-';
    }

    public static function e8(int $value): string
    {
        $digits = mb_str_pad((string) max(0, $value), 9, '0', STR_PAD_LEFT);
        $whole = ltrim(mb_substr($digits, 0, -8), '0');
        $fraction = rtrim(mb_substr($digits, -8), '0');

        return ($whole === '' ? '0' : $whole).'.'.mb_str_pad($fraction, 2, '0');
    }

    public static function bps(int $bps): string
    {
        $magnitude = abs($bps);

        return ($bps < 0 ? '-' : '').intdiv($magnitude, 100).'.'.sprintf('%02d', $magnitude % 100).' %';
    }

    private static function magnitude(int $cents): int
    {
        return $cents === PHP_INT_MIN ? PHP_INT_MAX : -$cents;
    }

    private static function localized(string $locale, int $dollars, int $rest, bool $negative): ?string
    {
        if (! array_key_exists($locale, self::$formatters)) {
            self::$formatters[$locale] = self::formatter($locale);
        }
        $entry = self::$formatters[$locale];
        if ($entry === false) {
            return null;
        }
        $digit = static fn (int $value): string => mb_chr($entry['zero'] + $value, 'UTF-8');
        $text = $entry['formatter']->format($negative ? -max(1, $dollars) : $dollars, NumberFormatter::TYPE_INT64);
        if (! is_string($text)) {
            return null;
        }
        $fraction = $entry['separator'].$digit(0).$digit(0);
        $at = mb_strrpos($text, $fraction, 0, 'UTF-8');
        if ($at === false) {
            return null;
        }
        $whole = mb_substr($text, 0, $at, 'UTF-8');
        if ($negative && $dollars === 0) {
            $one = mb_strrpos($whole, $digit(1), 0, 'UTF-8');
            if ($one === false) {
                return null;
            }
            $whole = mb_substr($whole, 0, $one, 'UTF-8').$digit(0).mb_substr($whole, $one + 1, null, 'UTF-8');
        }

        return $whole.$entry['separator'].$digit(intdiv($rest, 10)).$digit($rest % 10).mb_substr($text, $at + mb_strlen($fraction, 'UTF-8'), null, 'UTF-8');
    }

    /** @return array{formatter: NumberFormatter, separator: string, zero: int}|false */
    private static function formatter(string $locale): array|false
    {
        try {
            $formatter = new NumberFormatter(str_replace('-', '_', $locale), NumberFormatter::CURRENCY);
        } catch (IntlException|ValueError) {
            return false;
        }
        if (intl_is_failure($formatter->getErrorCode()) || ! $formatter->setTextAttribute(NumberFormatter::CURRENCY_CODE, 'USD')) {
            return false;
        }
        $formatter->setAttribute(NumberFormatter::MIN_FRACTION_DIGITS, 2);
        $formatter->setAttribute(NumberFormatter::MAX_FRACTION_DIGITS, 2);
        $separator = $formatter->getSymbol(NumberFormatter::MONETARY_SEPARATOR_SYMBOL);
        $zero = $formatter->getSymbol(NumberFormatter::ZERO_DIGIT_SYMBOL);
        $code = is_string($zero) && mb_strlen($zero, 'UTF-8') === 1 ? mb_ord($zero, 'UTF-8') : false;
        if (! is_string($separator) || $separator === '' || $code === false || IntlChar::charDigitValue($code) !== 0 || IntlChar::charDigitValue($code + 9) !== 9) {
            return false;
        }

        return ['formatter' => $formatter, 'separator' => $separator, 'zero' => $code];
    }
}
