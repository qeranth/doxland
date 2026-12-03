<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final class SocialCodes
{
    public const FREE_REACTIONS = ['plus', 'lol', 'heart', 'wow', 'hmm', 'thanks'];

    public const PREMIUM_REACTIONS = ['cheer', 'confused', 'approve', 'ugh', 'happy', 'starry'];

    public const REACTIONS = [...self::FREE_REACTIONS, ...self::PREMIUM_REACTIONS];

    public const CREW_TYPES = ['crew_invite', 'crew_request', 'crew_joined', 'crew_removed', 'crew_role'];

    public const FRIEND_TYPES = ['friend_request', 'friend_accepted'];

    public const GROUP_TYPES = ['group_invite', 'group_added', 'group_removed', 'group_role'];

    public const SEALED_ACTOR_TYPES = ['message_waiting', 'friend_request', 'friend_accepted', 'group_invite', 'group_added'];

    public const NOTIFICATION_TYPES = ['comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste', 'following_more',
        'badge', 'contest', 'moderation', 'legacy', ...self::CREW_TYPES, 'today', 'photo', 'message_waiting', ...self::FRIEND_TYPES, ...self::GROUP_TYPES];

    public const SWITCHABLE_TYPES = ['comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste', 'badge',
        'contest', 'moderation', 'legacy', 'crew', 'today', 'photo', 'message', 'friend', 'group'];

    public const SITE_DEFAULTS = ['comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste', 'badge',
        'contest', 'moderation', 'legacy', 'crew', 'today', 'photo', 'friend'];

    public const TELEGRAM_DEFAULTS = ['comment', 'reply', 'mention', 'milestone', 'contest', 'moderation', 'legacy', 'today'];

    public const EVENTS = ['accepted', 'refused', 'disqualified', 'voting', 'place', 'hidden', 'removed', 'restored', 'appeal', 'start', 'week', 'day',
        'public', 'review', 'blocked'];

    public const PHOTO_EVENTS = ['public', 'review', 'blocked', 'removed'];

    public const EVENT_TYPES = ['contest', 'moderation', 'legacy', 'photo'];

    public const BADGES = ['first_paste', 'ten_pastes', 'views_100', 'views_1000', 'well_liked', 'ascii_artist', 'conversation', 'helpful',
        'weekly_best', 'contest_entrant', 'contest_podium', 'contest_winner', 'paste_of_the_day'];

    public const THRESHOLDS = [10, 100, 1000, 10000];

    public const CONTEST_STATES = ['scheduled', 'entry', 'voting', 'counting', 'final'];

    public const ENTRY_STATES = ['pending', 'accepted', 'rejected', 'withdrawn', 'disqualified'];

    public const NOT_ELIGIBLE = ['age', 'activity', 'banned', 'account'];

    public const CONTEST_THEMES = ['rain', 'night_train', 'lighthouse', 'cat', 'robot', 'city', 'garden', 'space', 'ocean', 'mountain', 'coffee',
        'music', 'castle', 'forest', 'bicycle', 'map', 'clock', 'bridge', 'snow', 'fire', 'owl', 'ship', 'desert', 'market', 'keyboard', 'dragon',
        'tree', 'window', 'moon', 'bird', 'tea', 'train_station', 'island', 'book', 'storm', 'lantern', 'fish', 'rocket', 'village', 'cave',
        'harvest', 'kite', 'river', 'game', 'mask', 'friends', 'home', 'door'];

    public const WEEK = '/\A(20[0-9]{2})-w(0[1-9]|[1-4][0-9]|5[0-3])\z/';

    public const THEME_KEY = '/\A[a-z_]{2,32}\z/';

    public const MAX_COUNT = 1_000_000_000;

    /**
     * @param  array<array-key, mixed>  $data
     * @return list<value-of<self::REACTIONS>>
     */
    public static function reactionList(array $data, string $key): array
    {
        $values = $data[$key] ?? null;
        if (! is_array($values) || ! array_is_list($values) || count($values) > count(self::REACTIONS)) {
            throw CoreUnavailable::malformed($key);
        }
        $out = [];
        foreach (self::REACTIONS as $code) {
            if (in_array($code, $values, true)) {
                $out[] = $code;
            }
        }
        if (count($out) !== count($values)) {
            throw CoreUnavailable::malformed($key);
        }

        return $out;
    }

    /**
     * @param  list<mixed>  $values
     * @param  list<string>  $allowed
     * @return list<string>
     */
    public static function subset(array $values, array $allowed): array
    {
        $out = [];
        foreach ($allowed as $code) {
            if (in_array($code, $values, true)) {
                $out[] = $code;
            }
        }

        return $out;
    }
}
