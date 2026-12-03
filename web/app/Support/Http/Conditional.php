<?php

declare(strict_types=1);

namespace App\Support\Http;

use Carbon\CarbonImmutable;
use DateTimeImmutable;
use DateTimeZone;

final class Conditional
{
    public const MAX_TAG_HEADER_BYTES = 1024;

    public const MAX_TAGS = 16;

    public const MAX_RANGE_BYTES = 128;

    public const UNSATISFIABLE = 'unsatisfiable';

    private const ENTITY_TAG = '/\G[ \t]*(W\/)?"([\x21\x23-\x7E\x80-\xFF]*)"[ \t]*(?:,|\z)/';

    private const IMF_FIXDATE = '/\A(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun), [0-9]{2} (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec) [0-9]{4} [0-9]{2}:[0-9]{2}:[0-9]{2} GMT\z/';

    private const RANGE = '/\Abytes=([0-9]{1,15})?-([0-9]{1,15})?\z/';

    /** @return list<array{weak: bool, tag: string}>|'*'|null */
    public static function entityTags(?string $header): array|string|null
    {
        if ($header === null || $header === '' || mb_strlen($header, '8bit') > self::MAX_TAG_HEADER_BYTES) {
            return null;
        }
        if (trim($header, " \t") === '*') {
            return '*';
        }
        $tags = [];
        $offset = 0;
        $length = mb_strlen($header, '8bit');
        while ($offset < $length) {
            if (preg_match(self::ENTITY_TAG, $header, $match, 0, $offset) !== 1) {
                return null;
            }
            $tags[] = ['weak' => $match[1] === 'W/', 'tag' => $match[2]];
            if (count($tags) > self::MAX_TAGS) {
                return null;
            }
            $offset += mb_strlen($match[0], '8bit');
        }

        return $tags === [] ? null : $tags;
    }

    public static function quote(string $etag): string
    {
        return '"'.$etag.'"';
    }

    public static function noneMatch(?string $header, string $etag): bool
    {
        $tags = self::entityTags($header);
        if ($tags === '*') {
            return true;
        }
        foreach ($tags ?? [] as $candidate) {
            if (hash_equals($etag, $candidate['tag'])) {
                return true;
            }
        }

        return false;
    }

    public static function httpDate(CarbonImmutable $time): string
    {
        return $time->utc()->format('D, d M Y H:i:s').' GMT';
    }

    public static function parseHttpDate(?string $header): ?CarbonImmutable
    {
        if ($header === null || mb_strlen($header, '8bit') > 64 || preg_match(self::IMF_FIXDATE, $header) !== 1) {
            return null;
        }
        $parsed = DateTimeImmutable::createFromFormat('!D, d M Y H:i:s \G\M\T', $header, new DateTimeZone('UTC'));
        if ($parsed === false || $parsed->format('D, d M Y H:i:s').' GMT' !== $header) {
            return null;
        }

        return CarbonImmutable::instance($parsed);
    }

    public static function notModifiedSince(?string $header, CarbonImmutable $lastModified): bool
    {
        $since = self::parseHttpDate($header);

        return $since !== null && $lastModified->getTimestamp() <= $since->getTimestamp();
    }

    public static function rangeApplies(?string $ifRange, string $etag): bool
    {
        if ($ifRange === null) {
            return true;
        }
        $tags = self::entityTags($ifRange);
        if (! is_array($tags) || count($tags) !== 1 || $tags[0]['weak']) {
            return false;
        }

        return hash_equals($etag, $tags[0]['tag']);
    }

    /** @return array{0: int, 1: int}|'unsatisfiable'|null */
    public static function range(?string $header, int $size): array|string|null
    {
        if ($header === null || mb_strlen($header, '8bit') > self::MAX_RANGE_BYTES || $size < 0) {
            return null;
        }
        if (preg_match(self::RANGE, trim($header, " \t"), $match) !== 1) {
            return null;
        }
        $first = ($match[1] ?? '') === '' ? null : (int) $match[1];
        $last = ($match[2] ?? '') === '' ? null : (int) $match[2];
        if ($first === null && $last === null) {
            return null;
        }
        if ($first === null) {
            if ($last === 0 || $size === 0) {
                return self::UNSATISFIABLE;
            }

            return [max(0, $size - (int) $last), $size - 1];
        }
        if ($last !== null && $last < $first) {
            return null;
        }
        if ($first >= $size) {
            return self::UNSATISFIABLE;
        }

        return [$first, $last === null ? $size - 1 : min($last, $size - 1)];
    }
}
