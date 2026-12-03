<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final class Spans
{
    public const PROSE = 'prose';

    public const CODE = 'code';

    public const LOG = 'log';

    public const DIFF = 'diff';

    private const MARKDOWN = ['i', 'b', 'bi', 'c'];

    /**
     * @param  array<array-key, mixed>  $data
     * @param  self::PROSE|self::CODE|self::LOG|self::DIFF  $family
     * @return list<list<list<string>>>
     */
    public static function lines(array $data, string $key, string $family, bool $joiners, Scope $scope, int $count): array
    {
        $raw = Json::list($data, $key);
        if (count($raw) !== $count) {
            throw CoreUnavailable::malformed($key);
        }
        $lines = [];
        foreach ($raw as $line) {
            $lines[] = self::line($line, $family, $joiners, $scope);
        }

        return $lines;
    }

    /**
     * @param  self::PROSE|self::CODE|self::LOG|self::DIFF  $family
     * @return list<list<string>>
     */
    public static function line(mixed $line, string $family, bool $joiners, Scope $scope): array
    {
        if (! is_array($line) || ! array_is_list($line) || count($line) > Limits::LINE_SPANS_MAX) {
            throw CoreUnavailable::malformed('line');
        }
        $scope->spans(count($line));
        $links = 0;
        $spans = [];
        foreach ($line as $span) {
            if (! is_array($span) || ! array_is_list($span) || ! isset($span[0]) || ! is_string($span[0])) {
                throw CoreUnavailable::malformed('span');
            }
            $form = $span[0];
            if ($form === 'l' && $family === self::PROSE) {
                if (++$links > Limits::LINE_LINKS_MAX) {
                    throw CoreUnavailable::malformed('links');
                }
                $scope->link();
                $spans[] = self::link($span);

                continue;
            }
            $spans[] = match (true) {
                $form === 'x' => self::marker($span),
                $family === self::PROSE => self::plain($span, $form, $form === 't' || ($scope->markdown && in_array($form, self::MARKDOWN, true)), $joiners),
                $family === self::CODE => self::plain($span, $form, in_array($form, Vocabulary::CLASSES, true), false),
                $family === self::LOG => self::log($span, $form),
                default => self::plain($span, $form, $form === 't', false),
            };
        }

        return $spans;
    }

    public static function text(mixed $value, bool $joiners, int $maxChars = Limits::SHOWN_BYTES_MAX): string
    {
        if (! is_string($value) || $value === '' || str_contains($value, "\n")) {
            throw CoreUnavailable::malformed('span');
        }
        $bytes = mb_strlen($value, '8bit');
        if ($bytes > Limits::SHOWN_BYTES_MAX || ($bytes > $maxChars && mb_strlen($value) > $maxChars) || Markers::hidden($value, $joiners)) {
            throw CoreUnavailable::malformed('span');
        }

        return $value;
    }

    /**
     * @param  list<mixed>  $span
     * @return list<string>
     */
    private static function marker(array $span): array
    {
        $hex = $span[1] ?? null;
        if (count($span) !== 2 || ! is_string($hex) || Markers::codePoint($hex) === null) {
            throw CoreUnavailable::malformed('span');
        }

        return ['x', $hex];
    }

    /**
     * @param  list<mixed>  $span
     * @return list<string>
     */
    private static function plain(array $span, string $form, bool $known, bool $joiners): array
    {
        if (! $known || count($span) !== 2) {
            throw CoreUnavailable::malformed('span');
        }

        return [$form, self::text($span[1] ?? null, $joiners)];
    }

    /**
     * @param  list<mixed>  $span
     * @return list<string>
     */
    private static function log(array $span, string $form): array
    {
        if ($form !== 'lv') {
            return self::plain($span, $form, $form === 't' || $form === 'ts', false);
        }
        $level = $span[2] ?? null;
        if (count($span) !== 3 || ! is_string($level) || ! in_array($level, Vocabulary::LEVELS, true)) {
            throw CoreUnavailable::malformed('span');
        }

        return ['lv', self::text($span[1] ?? null, false), $level];
    }

    /**
     * @param  list<mixed>  $span
     * @return list<string>
     */
    private static function link(array $span): array
    {
        $href = $span[2] ?? null;
        if (count($span) !== 4 || ! is_string($href) || $href === '') {
            throw CoreUnavailable::malformed('span');
        }
        $source = self::text($span[1] ?? null, false);
        $display = self::text($span[3] ?? null, false);

        return Link::safe($href) ? ['l', $source, $href, $display] : ['t', $source];
    }
}
