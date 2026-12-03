@use('App\View\AsciiChart')
@use('App\View\Crews')
@use('App\View\DocumentView')
@use('App\View\Format')
@use('App\View\When')
@use('Carbon\CarbonImmutable')
@use('Illuminate\Support\HtmlString')
@extends('layouts.site')
@php
    $bio = $profile->publicBio($member->isBanned());
    $userName = $member->username;
    $signedIn = auth()->check();
    $perMonth = array_slice(array_values(array_map('intval', $stats->perMonth)), -12);
    $monthPeak = $perMonth === [] ? 0 : max($perMonth);
    $monthStart = CarbonImmutable::now('UTC')->startOfMonth();
    $chartLines = [];
    foreach ($perMonth as $monthIndex => $monthCount) {
        [$monthFill, $monthTrack] = AsciiChart::bar($monthCount, max(1, $monthPeak), 20);
        $chartLines[] = mb_str_pad(When::month($monthStart->subMonths(count($perMonth) - 1 - $monthIndex)), 5).$monthFill.str_repeat(' ', mb_strlen($monthTrack) + 1).Format::number($monthCount);
    }
    $topNumbers = ['reactions' => []];
    foreach ($stats->top as $topPaste) {
        $topNumbers['reactions'][$topPaste->id] = $topPaste->reactions;
    }
    $following = $relation !== null && $relation->following;
    $blocked = $relation !== null && $relation->blocked;
    $profileCrew = Crews::from($crew ?? null);
    $profileCrew = $profileCrew !== null && $profileCrew->state === 'active' && ! $profileCrew->checking() ? $profileCrew : null;
@endphp

@section('title', $userName)

@push('head')
<link rel="alternate" type="application/atom+xml" title="{{ __('common.feeds.user.title', ['username' => $userName]) }}" href="{{ route('feed.user', ['username' => $userName]) }}">
@endpush

@section('content')
<div class="profile">
<div class="profile-id">
@if ($banner !== null && $banner->shown())
<pre class="profile-banner" dir="ltr" tabindex="0" role="img" aria-label="{{ __('public.profile.banner_label', ['name' => $userName]) }}">{{ $banner->text }}</pre>
@endif
<h2><x-name :user="$profile" :name="$userName" :rank="$profile->rank" context="profile" :link="false" /></h2>
<p class="meta">{{ __('public.profile.joined', ['date' => When::date($member->created_at)]) }}</p>
@if ($profileCrew !== null)
<p class="meta profile-crew">{{ Format::rich('public.profile.crew', ['name' => $profileCrew->name() ?? '', 'tag' => new HtmlString('<a class="crew-tag" href="'.e($profileCrew->url()).'" dir="ltr">'.e($profileCrew->label()).'</a>')]) }}</p>
@endif
<div class="profile-acts">
@if ($isSelf)
<a class="btn" href="{{ url('/account/showcase') }}">[&nbsp;{{ __('public.profile.edit_page') }}&nbsp;]</a>
@elseif ($signedIn && ! $blocked)
<div data-swap data-name="{{ $userName }}">
<form method="post" action="{{ url('/u/'.$userName.'/follow') }}" data-toast="followed" @if ($following) hidden @endif>@csrf<x-button :primary="true">{{ __('public.profile.follow') }}</x-button></form>
<form method="post" action="{{ url('/u/'.$userName.'/unfollow') }}" data-toast="unfollowed" @unless ($following) hidden @endunless>@csrf<x-button aria-pressed="true" :title="__('public.profile.unfollow')">{{ __('public.profile.following') }}</x-button></form>
</div>
@elseif (! $signedIn)
<a class="btn primary" href="{{ route('login.back', ['path' => 'u/'.$userName]) }}">[&nbsp;{{ __('public.profile.follow') }}&nbsp;]</a>
@endif
@if (! $isSelf && $signedIn && ! $blocked && data_get($relation, 'canMessage') === true && config('doxland.messages') !== 'off')
<a class="btn" href="{{ url('/messages/'.$userName) }}">[&nbsp;{{ __('public.profile.message') }}&nbsp;]</a>
@endif
@if (! $isSelf && $signedIn && ! $blocked)
@include('user.partials.friend', ['friendUser' => $userName])
@endif
<x-menu :label="__('common.menu.more')" :hint="__('public.profile.more_hint', ['name' => $userName])">
<li><a href="{{ route('user.collections', ['username' => $userName]) }}">{{ __('public.user.collections') }}</a></li>
<li><a href="{{ route('feed.user', ['username' => $userName]) }}" title="{{ __('common.lists.feed_title') }}">{{ __('common.lists.feed') }}</a></li>
@unless ($isSelf)
<li class="sep" role="separator"></li>
<li><a href="{{ url('/u/'.$userName.'/report') }}">{{ __('public.profile.report_user') }}</a></li>
@if ($signedIn)
@if ($blocked)
<li><form method="post" action="{{ url('/u/'.$userName.'/unblock') }}">@csrf<button type="submit" class="linkish">{{ __('public.profile.unblock') }}</button></form></li>
@else
<li><form method="post" action="{{ url('/u/'.$userName.'/block') }}">@csrf<input type="hidden" name="confirm" value="1"><button type="submit" class="linkish danger" data-confirm="{{ __('public.profile.block_confirm', ['name' => $userName]) }}">{{ __('public.profile.block') }}</button></form></li>
@endif
@endif
@endunless
</x-menu>
</div>
@if ($bio !== null)
<div class="bio" dir="auto" data-user-content>{{ new HtmlString(DocumentView::marked($bio['text'], true)) }}</div>
@endif
</div>
<aside class="profile-stats" aria-label="{{ __('public.profile.stats_label') }}">
<p>{{ __('public.profile.stats', [
    'pastes' => trans_choice('public.profile.pastes', $stats->pastes, ['count' => Format::number($stats->pastes)]),
    'views' => trans_choice('public.profile.views', $stats->views, ['count' => Format::number($stats->views)]),
    'reactions' => trans_choice('public.profile.reactions', $stats->reactions, ['count' => Format::number($stats->reactions)]),
]) }}</p>
<p>@if ($isSelf)<a href="{{ url('/u/'.$userName.'/followers') }}" data-count-of="followers">{{ trans_choice('public.profile.followers', $stats->followers, ['count' => Format::number($stats->followers)]) }}</a>@else<span data-count-of="followers">{{ trans_choice('public.profile.followers', $stats->followers, ['count' => Format::number($stats->followers)]) }}</span>@endif
@if (is_int($friendsCount ?? null)) · <a href="{{ route('user.friends', ['username' => $userName]) }}">{{ trans_choice('community.friends.count', $friendsCount, ['count' => Format::number($friendsCount)]) }}</a>@endif</p>
@if ($badges !== [])
<ul class="badges" aria-label="{{ __('public.profile.badges') }}">
@foreach (array_slice($badges, 0, 8) as $badge)
<li><x-badge :code="$badge->badge" :times="$badge->times" /></li>
@endforeach
</ul>
@endif
</aside>
</div>
@if ($profile->pins !== [])
<section aria-labelledby="pinned">
<h2 id="pinned">{{ __('public.profile.pinned') }}</h2>
<x-paste-list :pastes="$profile->pins" :show="['noauthor']" :peek="true" :compact="true" />
</section>
@endif
@if ($stats->top !== [])
<section aria-labelledby="top">
<h2 id="top">{{ __('public.profile.top') }}</h2>
<x-paste-list :pastes="$stats->top" :show="['noauthor', 'reactions']" :numbers="$topNumbers" :peek="true" :compact="true" />
</section>
@endif
<section aria-labelledby="pastes">
<h2 id="pastes">{{ __('public.user.pastes', ['name' => $userName]) }}</h2>
@if ($page->items === [])
<x-empty :text="__('public.user.empty')" />
@else
<x-paste-list :pastes="$page->items" :show="['noauthor']" :peek="true" />
@endif
<x-pager :next="$next" :first="$isFirst ? null : route('user.show', ['username' => $userName])" />
</section>
@if ($monthPeak > 0)
<section aria-labelledby="per-month">
<h2 id="per-month">{{ __('public.profile.per_month') }}</h2>
<div class="chart" tabindex="0" role="region" aria-labelledby="per-month" data-scroll-box data-cue="{{ __('common.scroll.cue') }}"><pre>{{ implode("\n", $chartLines) }}</pre></div>
</section>
@endif
@endsection
