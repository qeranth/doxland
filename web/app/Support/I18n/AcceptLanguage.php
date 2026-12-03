<?php

declare(strict_types=1);

namespace App\Support\I18n;

final class AcceptLanguage
{
    public const MAX_BYTES = 1024;

    public const MAX_ENTRIES = 32;

    private const ENTRY = '/\A[ \t]*([A-Za-z]{1,8}(?:-[A-Za-z0-9]{1,8}){0,7})[ \t]*(?:;[ \t]*[qQ][ \t]*=[ \t]*(0(?:\.[0-9]{0,3})?|1(?:\.0{0,3})?))?[ \t]*\z/';

    /** @return list<non-empty-string> */
    public static function parse(?string $header): array
    {
        if ($header === null || $header === '' || mb_strlen($header, '8bit') > self::MAX_BYTES || preg_match('/[^\x20-\x7E\t]/', $header) === 1) {
            return [];
        }
        $candidates = [];
        foreach (array_slice(explode(',', $header), 0, self::MAX_ENTRIES) as $position => $part) {
            if (preg_match(self::ENTRY, $part, $match) !== 1) {
                continue;
            }
            $quality = isset($match[2]) ? (int) round(((float) $match[2]) * 1000) : 1000;
            if ($quality <= 0) {
                continue;
            }
            $tag = mb_strtolower($match[1]);
            if ($tag === '') {
                continue;
            }
            $candidates[] = ['tag' => $tag, 'q' => $quality, 'pos' => $position];
        }
        usort($candidates, static fn (array $a, array $b): int => [$b['q'], $a['pos']] <=> [$a['q'], $b['pos']]);
        $tags = [];
        foreach ($candidates as $candidate) {
            if (! in_array($candidate['tag'], $tags, true)) {
                $tags[] = $candidate['tag'];
            }
        }

        return $tags;
    }
}
