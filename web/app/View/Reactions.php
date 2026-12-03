<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\SocialCodes;

final class Reactions
{
    public const GLYPHS = [
        'plus' => '+1',
        'lol' => 'lol',
        'heart' => '<3',
        'wow' => 'wow',
        'hmm' => 'hmm',
        'thanks' => 'thx',
        'cheer' => '\o/',
        'confused' => 'o_O',
        'approve' => '(y)',
        'ugh' => '>_<',
        'happy' => '^_^',
        'starry' => '*_*',
    ];

    public const FREE = SocialCodes::FREE_REACTIONS;

    public const PREMIUM = SocialCodes::PREMIUM_REACTIONS;

    public const MAX_COUNT = SocialCodes::MAX_COUNT;

    /**
     * @param  array<array-key, mixed>  $counts
     * @return array<string, int>
     */
    public static function counts(array $counts): array
    {
        $out = [];
        foreach (self::GLYPHS as $code => $glyph) {
            $count = $counts[$code] ?? null;
            if (is_int($count) && $count > 0 && $count <= self::MAX_COUNT) {
                $out[$code] = $count;
            }
        }

        return $out;
    }

    /**
     * @param  array<array-key, mixed>  $mine
     * @return list<string>
     */
    public static function mine(array $mine): array
    {
        return array_values(array_filter(array_keys(self::GLYPHS), static fn (string $code): bool => in_array($code, $mine, true)));
    }

    /** @return list<string> */
    public static function available(bool $premium): array
    {
        return $premium ? [...self::FREE, ...self::PREMIUM] : self::FREE;
    }

    public static function label(string $code, int $count): string
    {
        return Text::choice('public.reactions.count', $count, [
            'name' => Text::get('public.reactions.names.'.$code),
            'count' => Format::number($count),
        ]);
    }
}
