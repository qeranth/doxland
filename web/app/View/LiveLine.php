<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\PasteMeta;
use App\View\Components\Name;
use App\View\Panel\ContestThemes;
use App\View\Panel\Week;
use Carbon\CarbonImmutable;
use Illuminate\Support\HtmlString;

final class LiveLine
{
    public const KINDS = ['posted', 'today', 'contest_voting', 'contest_results', 'best'];

    public const PASTE_KINDS = ['posted', 'today', 'contest_results'];

    public static function kind(mixed $event): ?string
    {
        $kind = data_get($event, 'kind');
        if (! is_string($kind) || ! in_array($kind, self::KINDS, true)) {
            return null;
        }
        if (in_array($kind, self::PASTE_KINDS, true) && ! self::paste($event) instanceof PasteMeta) {
            return null;
        }

        return $kind;
    }

    public static function paste(mixed $event): ?PasteMeta
    {
        $paste = data_get($event, 'paste');

        return $paste instanceof PasteMeta ? $paste : null;
    }

    public static function owner(mixed $event): ?NameRef
    {
        $paste = self::paste($event);

        return $paste === null ? null : NameRef::from($paste->ownerRef, $paste->ownerName, $paste->ownerRank);
    }

    public static function text(mixed $event): HtmlString
    {
        $kind = self::kind($event);
        if ($kind === null) {
            return new HtmlString('');
        }
        $paste = self::paste($event);
        $owner = self::owner($event);
        $theme = data_get($event, 'theme');
        $week = data_get($event, 'week');
        $parsed = is_string($week) ? Week::parse($week) : null;
        $replace = [
            'title' => $paste === null ? '' : new HtmlString('<a class="t-link" href="'.e(route('paste.show', ['id' => $paste->id])).'" dir="auto"><bdi>'.e(Format::title($paste) === '' ? Text::get('public.untitled') : Format::title($paste)).'</bdi></a>'),
            'author' => $owner !== null ? Name::html($owner, 'list') : Text::get('public.meta.by_anonymous'),
            'theme' => is_string($theme) ? ContestThemes::name($theme) : '',
            'range' => $parsed !== null ? $parsed->range() : '',
        ];

        return Format::rich('public.live.'.$kind, $replace);
    }

    public static function meta(mixed $event): HtmlString
    {
        $at = data_get($event, 'at');
        $parts = [];
        if ($at instanceof CarbonImmutable) {
            $parts[] = When::html($at)->toHtml();
        }
        $paste = self::paste($event);
        if ($paste !== null) {
            $photos = $paste->photoCount;
            $parts[] = $photos > 0
                ? e(Text::choice('public.meta.photos', $photos, ['count' => Format::number($photos)]))
                : e(Text::choice('public.meta.lines', $paste->lineCount, ['count' => Format::number($paste->lineCount)]));
        }

        return new HtmlString(implode(' · ', $parts));
    }
}
