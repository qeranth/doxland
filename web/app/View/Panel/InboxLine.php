<?php

declare(strict_types=1);

namespace App\View\Panel;

use App\Core\Data\Notification;
use App\View\Components\Name;
use App\View\Crews;
use App\View\Format;
use App\View\NameRef;
use App\View\Reactions;
use App\View\Text;
use Illuminate\Support\HtmlString;

final class InboxLine
{
    public const MODERATION_EVENTS = ['hidden', 'removed', 'restored'];

    public const CONTEST_EVENTS = ['accepted', 'refused', 'disqualified', 'voting', 'place'];

    public const KEYS = [
        'comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste', 'following_more', 'badge', 'legacy',
        'contest_accepted', 'contest_refused', 'contest_disqualified', 'contest_voting', 'contest_place',
        'moderation_hidden', 'moderation_removed', 'moderation_restored', 'appeal_decided',
        'crew_invite', 'crew_request', 'crew_joined', 'crew_removed', 'crew_role', 'today', 'photo_held', 'photo_removed',
        'friend_request', 'friend_accepted', 'group_invite', 'group_added', 'group_removed', 'group_role', 'message_waiting',
    ];

    public const PLACES = [
        'friend_request' => '/friends/requests',
        'friend_accepted' => '/friends',
        'group_invite' => '/groups/invites',
        'group_added' => '/groups',
        'group_removed' => '/groups',
        'group_role' => '/groups',
        'message_waiting' => '/messages',
    ];

    public const CREW_EVENTS = ['crew_invite', 'crew_request', 'crew_joined', 'crew_removed', 'crew_role'];

    public const PHOTO_EVENTS = ['held', 'removed'];

    public const PLURAL = ['reaction', 'following_more'];

    public static function text(Notification $item): HtmlString
    {
        $replace = [
            'actor' => self::actor($item),
            'paste' => self::paste($item),
            'codes' => implode(' ', array_map(static fn (string $code): string => Reactions::GLYPHS[$code], Reactions::mine($item->codes))),
            'count' => Format::number($item->type === 'milestone' ? ($item->threshold ?? $item->count) : $item->count),
            'badge' => self::badge($item->badge),
            'theme' => $item->contest !== null ? ContestThemes::name($item->contest->theme) : '',
            'place' => Format::number($item->contest->place ?? 0),
            'title' => self::paste($item),
            'tag' => self::crewLabel($item),
            'role' => self::role($item),
        ];
        $key = self::key($item);

        return Format::rich('community.inbox.types.'.$key, $replace, in_array($key, self::PLURAL, true) ? $item->count : null);
    }

    public static function url(Notification $item): string
    {
        $paste = $item->paste;
        $key = self::key($item);

        return match (true) {
            $key === 'follow' && $item->actor !== null => route('user.show', ['username' => $item->actor->username]),
            $key === 'following_more' => route('following'),
            $key === 'badge' => route('account.badges'),
            $key === 'contest_voting' && $item->contest !== null => route('contest.week', ['week' => $item->contest->week]),
            $key === 'crew_invite' => url('/account/crew'),
            isset(self::PLACES[$key]) => url(self::PLACES[$key]),
            in_array($key, self::CREW_EVENTS, true) && self::crew($item) !== null => url('/crew/'.self::crew($item).($key === 'crew_request' ? '/members' : '')),
            $paste === null => route('inbox'),
            in_array($key, ['comment', 'reply', 'mention'], true) && $item->commentId !== null => route('paste.show', ['id' => $paste->id]).'#c-'.$item->commentId,
            $key === 'reaction' => route('paste.show', ['id' => $paste->id]).($item->commentId !== null ? '#c-'.$item->commentId : '#reactions'),
            default => route('paste.show', ['id' => $paste->id]),
        };
    }

    public static function key(Notification $item): string
    {
        return match (true) {
            $item->type === 'moderation' && $item->event === 'appeal' => 'appeal_decided',
            $item->type === 'moderation' && in_array($item->event, self::MODERATION_EVENTS, true) => 'moderation_'.$item->event,
            $item->type === 'contest' && in_array($item->event, self::CONTEST_EVENTS, true) => 'contest_'.$item->event,
            $item->type === 'photo' && in_array($item->event, self::PHOTO_EVENTS, true) => 'photo_'.$item->event,
            default => $item->type,
        };
    }

    private static function actor(Notification $item): HtmlString
    {
        if ($item->actor === null) {
            return new HtmlString(e(Text::get('community.inbox.deleted_account')));
        }

        $ref = NameRef::from($item->actor);

        return new HtmlString('<bdi class="cm-actor">'.($ref === null ? e($item->actor->username) : Name::html($ref, 'inbox', false)->toHtml()).'</bdi>');
    }

    private static function paste(Notification $item): HtmlString
    {
        $paste = $item->paste;
        if ($paste === null) {
            return new HtmlString(e(Text::get('community.inbox.gone_paste')));
        }
        if ($paste->protected) {
            return new HtmlString('<span class="cm-paste" data-vault-paste="'.e($paste->id).'">'.e(Text::get('community.inbox.protected')).'</span>');
        }
        $title = Format::cleanTitle($paste->title ?? '');
        if ($title === '') {
            return new HtmlString('<span class="cm-paste">'.e(Text::get('community.inbox.untitled')).'</span>');
        }

        return new HtmlString('<bdi class="cm-paste" dir="auto">'.e($title).'</bdi>');
    }

    public static function crew(Notification $item): ?string
    {
        $tag = $item->crewTag;

        return $tag !== null && preg_match(NameRef::CREW_TAG, $tag) === 1 ? $tag : null;
    }

    private static function crewLabel(Notification $item): HtmlString
    {
        $tag = self::crew($item);

        return new HtmlString($tag === null ? '' : '<span class="crew-tag" dir="ltr">&lt;'.e(mb_strtoupper($tag)).'&gt;</span>');
    }

    private static function role(Notification $item): string
    {
        $role = $item->event;

        return $item->type === 'crew_role' && in_array($role, Crews::ROLES, true) ? Text::get('public.crew.roles.'.$role) : '';
    }

    private static function badge(?string $code): HtmlString
    {
        $known = Badges::known($code);
        if ($known === null) {
            return new HtmlString('');
        }

        return new HtmlString('<span class="badge'.($known === 'contest_winner' ? ' badge-winner' : '').'">{'.e(Text::get('community.badges.'.$known.'.name')).'}</span>');
    }
}
