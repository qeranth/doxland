<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\PasteMeta;
use App\Core\Data\Snippet;
use App\Support\I18n\Formatter;
use Carbon\CarbonImmutable;
use DateTimeInterface;
use Illuminate\Support\HtmlString;
use IntlCalendar;
use IntlDateFormatter;
use IntlException;
use NumberFormatter;
use ValueError;

final class Format
{
    public const TITLE_MAX_CHARS = 200;

    private const BIDI = '/[\x{061C}\x{200E}\x{200F}\x{202A}-\x{202E}\x{2066}-\x{2069}]/u';

    private const CONTROL = '/[\x{0000}-\x{001F}\x{007F}-\x{009F}\x{2028}\x{2029}]+/u';

    private const VISIBLE = '/[^\s\x{00AD}\x{034F}\x{115F}\x{1160}\x{180E}\x{200B}-\x{200D}\x{2060}-\x{2064}\x{3164}\x{FEFF}\x{FFA0}]/u';

    private const UNITS = [['kib', 1024], ['mib', 1_048_576], ['gib', 1_073_741_824]];

    private const RICH_OPEN = "\u{E000}";

    private const RICH_CLOSE = "\u{E001}";

    private const BRACKET_LABEL = '/\[ [^\[\]<>\n]{1,80} \]/u';

    /** @var array<string, NumberFormatter|false> */
    private static array $digits = [];

    /** @var array<string, IntlDateFormatter|false> */
    private static array $dates = [];

    public static function number(int $value): string
    {
        return Formatter::number($value, app()->getLocale());
    }

    public static function digits(int $value): string
    {
        $locale = app()->getLocale();
        if (! array_key_exists($locale, self::$digits)) {
            self::$digits[$locale] = self::digitFormatter($locale);
        }
        $formatter = self::$digits[$locale];
        $text = $formatter === false ? false : $formatter->format($value, NumberFormatter::TYPE_INT64);

        return is_string($text) && $text !== '' ? $text : (string) $value;
    }

    public static function size(int $bytes): string
    {
        $locale = app()->getLocale();
        $bytes = max(0, $bytes);
        if ($bytes < 1024) {
            return Text::get('common.units.bytes', ['size' => Formatter::number($bytes, $locale)]);
        }
        $index = 0;
        while ($index < count(self::UNITS) - 1 && round($bytes / self::UNITS[$index][1], 1) >= 1024) {
            $index++;
        }
        [$unit, $base] = self::UNITS[$index];

        return Text::get('common.units.'.$unit, ['size' => Formatter::decimal($bytes / $base, $locale, 1)]);
    }

    public static function bytes(int $bytes): string
    {
        $locale = app()->getLocale();
        $bytes = max(0, $bytes);
        $kilobytes = $bytes === 0 ? 0.0 : max(0.1, round($bytes / 1024, 1));
        [$unit, $rounded] = $kilobytes >= 1024 ? ['mb', round($bytes / 1_048_576, 1)] : ['kb', $kilobytes];
        $size = $rounded === floor($rounded) ? Formatter::number((int) $rounded, $locale) : Formatter::decimal($rounded, $locale, 1);

        return Text::get('common.units.'.$unit, ['size' => $size]);
    }

    public static function time(CarbonImmutable $time): string
    {
        return Formatter::stamp($time, app()->getLocale());
    }

    public static function timeUtc(CarbonImmutable $time): string
    {
        return Text::get('common.units.utc', ['time' => Formatter::stamp($time, app()->getLocale())]);
    }

    public static function compactDate(CarbonImmutable $time): string
    {
        return Formatter::compactDate($time, app()->getLocale());
    }

    public static function date(DateTimeInterface $time): string
    {
        $locale = app()->getLocale();
        if (! array_key_exists($locale, self::$dates)) {
            self::$dates[$locale] = self::dateFormatter($locale);
        }
        $formatter = self::$dates[$locale];
        $text = $formatter === false ? false : $formatter->format($time->getTimestamp());

        return is_string($text) && $text !== '' ? $text : gmdate('Y-m-d', $time->getTimestamp());
    }

    public static function iso(CarbonImmutable $time): string
    {
        return $time->utc()->format('Y-m-d\TH:i:s\Z');
    }

    public static function title(PasteMeta $paste): string
    {
        return self::cleanTitle($paste->title);
    }

    public static function snippet(Snippet $snippet): HtmlString
    {
        $html = '';
        foreach ($snippet->segments as $segment) {
            $text = e($segment['text']);
            $html .= $segment['mark'] ? '<mark>'.$text.'</mark>' : $text;
        }

        return new HtmlString($html);
    }

    /** @param array<string, string|int|HtmlString> $replace */
    public static function rich(string $key, array $replace = [], ?int $count = null): HtmlString
    {
        $text = [];
        $html = [];
        foreach ($replace as $name => $value) {
            if ($value instanceof HtmlString) {
                $marker = self::RICH_OPEN.count($html).self::RICH_CLOSE;
                $html[$marker] = $value->toHtml();
                $text[$name] = $marker;
            } else {
                $text[$name] = str_replace([self::RICH_OPEN, self::RICH_CLOSE], '', is_int($value) ? self::number($value) : $value);
            }
        }
        $line = $count === null ? __($key, $text) : trans_choice($key, $count, $text);

        $escaped = CodeTable::escape(is_string($line) ? $line : $key);
        $kept = preg_replace(self::BRACKET_LABEL, '<span class="nowrap">$0</span>', $escaped) ?? $escaped;

        return new HtmlString(strtr($kept, $html));
    }

    public static function verbatim(string $text): HtmlString
    {
        return new HtmlString(str_replace("\r", '&#13;', CodeTable::escape($text)));
    }

    public static function fraction(int $part, int $whole): HtmlString
    {
        return new HtmlString('<bdi class="nowrap" dir="ltr">'.CodeTable::escape(self::number($part).' / '.self::number($whole)).'</bdi>');
    }

    public static function timeTag(CarbonImmutable $time, bool $utc = true): HtmlString
    {
        return new HtmlString('<time datetime="'.self::iso($time).'">'.CodeTable::escape($utc ? self::timeUtc($time) : self::time($time)).'</time>');
    }

    public static function cleanTitle(string $title): string
    {
        if (! mb_check_encoding($title, 'UTF-8')) {
            $title = mb_scrub($title, 'UTF-8');
        }
        $title = preg_replace(self::BIDI, '', $title) ?? '';
        $title = preg_replace(self::CONTROL, ' ', $title) ?? '';
        $title = preg_replace(['/[\s\p{Z}]{2,}/u', '/\A[\s\p{Z}]+|[\s\p{Z}]+\z/u'], [' ', ''], $title) ?? '';
        if (mb_strlen($title, 'UTF-8') > self::TITLE_MAX_CHARS) {
            $title = rtrim(mb_substr($title, 0, self::TITLE_MAX_CHARS - 1, 'UTF-8')).'…';
        }

        return preg_match(self::VISIBLE, $title) === 1 ? $title : Text::get('public.untitled');
    }

    private static function digitFormatter(string $locale): NumberFormatter|false
    {
        try {
            $formatter = new NumberFormatter(str_replace('-', '_', $locale), NumberFormatter::DECIMAL);
        } catch (IntlException|ValueError) {
            return false;
        }
        if (intl_is_failure($formatter->getErrorCode())) {
            return false;
        }
        $formatter->setAttribute(NumberFormatter::GROUPING_USED, 0);
        $formatter->setAttribute(NumberFormatter::MAX_FRACTION_DIGITS, 0);

        return $formatter;
    }

    private static function dateFormatter(string $locale): IntlDateFormatter|false
    {
        $icu = str_replace('-', '_', $locale);
        try {
            $calendar = IntlCalendar::createInstance('UTC', $icu.'@calendar=gregorian');
            if ($calendar === null) {
                return false;
            }
            $formatter = new IntlDateFormatter($icu, IntlDateFormatter::NONE, IntlDateFormatter::NONE, 'UTC', $calendar, 'yyyy-MM-dd');
        } catch (IntlException|ValueError) {
            return false;
        }

        return intl_is_failure($formatter->getErrorCode()) ? false : $formatter;
    }
}
