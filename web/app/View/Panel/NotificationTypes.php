<?php

declare(strict_types=1);

namespace App\View\Panel;

final class NotificationTypes
{
    public const ALL = [
        'reply',
        'comment',
        'mention',
        'reaction',
        'follow',
        'milestone',
        'following_paste',
        'badge',
        'contest',
        'moderation',
        'crew',
        'today',
        'photo',
        'message',
        'friend',
        'group',
    ];

    public const TELEGRAM_ONLY = ['message', 'group'];

    /** @param list<string> $enabled */
    public static function countOn(array $enabled): int
    {
        return count(array_intersect(self::ALL, $enabled));
    }

    /** @param list<string> $enabled */
    public static function countSiteOn(array $enabled): int
    {
        return count(array_diff(array_intersect(self::ALL, $enabled), self::TELEGRAM_ONLY));
    }
}
