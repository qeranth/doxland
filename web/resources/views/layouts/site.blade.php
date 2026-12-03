@use('App\View\FontPreload')
@use('App\View\Format')
@use('App\View\JsonScript')
@use('App\View\NavEnvelope')
@use('App\View\PageModules')
@use('App\View\Theme')
@use('App\View\Composers\SiteComposer')
@use('Illuminate\Support\Facades\Vite')
@use('Illuminate\Support\HtmlString')
@php
    $siteRouteName = is_string($siteRoute) ? $siteRoute : '';
    $siteStarts = static fn (string $prefix): bool => str_starts_with($siteRouteName, $prefix);
    $siteUnread = $shell->unread;
    $siteCrew = $shell->crew;
    $siteOg = isset($og) && is_array($og) && is_string($og['title'] ?? null) ? $og : null;
    $siteImage = is_string($siteOg['image'] ?? null) ? $siteOg['image'] : url('/og/default.png');
    $sitePath = request()->getPathInfo();
    $siteModules = PageModules::parse($__env->yieldContent('modules'));
    $siteTabs = trim($__env->yieldPushContent('tabs'));
    $siteTabs = $siteTabs === '' ? null : strtok($siteTabs, "\n");
    $siteEnvelope = null;
    if ($navFragment) {
        $siteEnvelope = NavEnvelope::render(
            shell: $shell,
            status: isset($errorStatus) && is_int($errorStatus) ? $errorStatus : 200,
            path: $sitePath,
            title: $__env->hasSection('title') ? NavEnvelope::plain($__env->yieldContent('title')).' - doxland' : 'doxland',
            lang: $siteLang,
            dir: $siteDir,
            robots: $__env->hasSection('robots') ? NavEnvelope::plain($__env->yieldContent('robots')) : null,
            canonical: $__env->hasSection('canonical') ? NavEnvelope::plain($__env->yieldContent('canonical')) : null,
            og: $siteOg === null ? null : ['title' => $siteOg['title'], 'description' => is_string($siteOg['description'] ?? null) ? $siteOg['description'] : null, 'image' => $siteImage],
            modules: $siteModules,
            class: $pageClass,
            tabs: $siteTabs,
            focus: $__env->hasSection('focus') ? NavEnvelope::plain($__env->yieldContent('focus')) : null,
            main: $__env->make('layouts.partials.main')->render(),
        );
    }
@endphp
@if ($siteEnvelope !== null)
{!! $siteEnvelope !!}
@else
<!DOCTYPE html>
<html lang="{{ $siteLang }}" dir="{{ $siteDir }}" data-theme="{{ $prefs['theme'] }}" @if ($shell->nav) data-nav="off" @endif data-role="{{ $shell->role }}" @if ($shell->rank !== null) data-rank="{{ $shell->rank }}" @endif>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark">
<meta name="theme-color" content="{{ Theme::background($prefs['theme']) }}">
<meta name="referrer" content="no-referrer">
<link rel="icon" href="{{ url('/favicon.svg') }}" type="image/svg+xml">
<link rel="icon" href="{{ url('/favicon.ico') }}" sizes="48x48">
<link rel="apple-touch-icon" href="{{ url('/icons/apple-touch-icon.png') }}">
<link rel="manifest" href="{{ url('/manifest/'.$prefs['theme'].'.webmanifest') }}">
@if ($siteForms)
<meta name="csrf-token" content="{{ csrf_token() }}">
@endif
@if ($shell->marker !== null)
<meta name="doxland-session" content="{{ $shell->marker }}">
@endif
@if ($shell->user !== null)
<meta name="doxland-user" content="{{ $shell->user }}">
@endif
@if ($shell->nav && $shell->assets !== null)
<meta name="doxland-assets" content="{{ $shell->assets }}">
@endif
@hasSection('robots')
<meta name="robots" content="@yield('robots')">
@endif
@hasSection('canonical')
<link rel="canonical" href="@yield('canonical')">
@endif
<title>@hasSection('title')@yield('title') - doxland @else{{ 'doxland' }}@endif</title>
@if ($siteOg !== null)
<meta property="og:site_name" content="doxland">
<meta property="og:title" content="{{ $siteOg['title'] }}">
@if (is_string($siteOg['description'] ?? null))
<meta property="og:description" content="{{ $siteOg['description'] }}">
@endif
@else
<meta property="og:title" content="doxland">
@endif
<meta property="og:image" content="{{ $siteImage }}">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:image" content="{{ $siteImage }}">
@stack('head')
{{ FontPreload::tag() }}
@vite(['resources/css/doxland.css', 'resources/ts/entries/common.ts'])
@if ($siteModules !== [])
@vite(PageModules::entries($siteModules))
@endif
@stack('scripts')
</head>
<body>
<a class="skip" href="#main">{{ __('common.skip') }}</a>
<div class="wrap">
<header @class(['site-head', 'compact' => $compactHeader, 'full' => ! $compactHeader])>
@include('layouts.partials.head-parts', ['headVariant' => $compactHeader ? 'compact' : 'full'])
@unless ($compactHeader)
<div class="navs">
@endunless
<nav class="nav-main" aria-label="{{ __('common.nav.label') }}" data-box="{{ $shell->box() }}">
<ul>
<li><a class="primary" href="{{ route('paste.new') }}" data-nav="new" @if ($shell->current('new', $siteRouteName)) aria-current="page" @endif>@include('layouts.partials.nav-label', ['label' => __('common.nav.new')])</a></li>
<li><a href="{{ url('/browse') }}" data-nav="browse" @if ($shell->current('browse', $siteRouteName)) aria-current="page" @endif>@include('layouts.partials.nav-label', ['label' => __('common.nav.browse')])</a></li>
<li><a href="{{ route('search') }}" data-nav="search" @if ($shell->current('search', $siteRouteName)) aria-current="page" @endif>@include('layouts.partials.nav-label', ['label' => __('common.nav.search')])</a></li>
</ul>
</nav>
<nav class="nav-acct" aria-label="{{ __('common.nav.account_label') }}">
<ul>
@if ($me === null)
<li><a href="{{ url('/login') }}" @if ($shell->account === 'login') aria-current="page" @endif>[&nbsp;{{ __('common.nav.login') }}&nbsp;]</a></li>
@else
<li class="acct-inbox"><a href="{{ url('/inbox') }}" @if ($shell->account === 'inbox') aria-current="page" @endif @if ($siteUnread > 0) aria-label="{{ trans_choice('common.nav.inbox_unread', $siteUnread, ['count' => Format::number($siteUnread)]) }}" @endif>[&nbsp;{{ __('common.nav.inbox') }}<span class="inbox-n" data-inbox-count data-count-url="{{ url('/inbox/count') }}" @if ($siteUnread === 0) hidden @endif>{{ $siteUnread > 99 ? '99+' : Format::number($siteUnread) }}</span>&nbsp;]</a></li>
<li>
<x-menu :label="__('common.nav.me')" :aria="__('common.nav.me_label')" class="menu-me" :current="$shell->account === 'me'" :count="$siteUnread">
<li class="menu-inbox"><a href="{{ url('/inbox') }}">{{ __('common.nav.inbox') }}<span class="inbox-n" data-inbox-count @if ($siteUnread === 0) hidden @endif>{{ $siteUnread > 99 ? '99+' : Format::number($siteUnread) }}</span></a></li>
<li><span class="menu-head"><bdi>{{ $me['username'] }}</bdi><x-rank-badge :rank="$me['rank']" /></span></li>
<li><a href="{{ url('/account/pastes') }}">{{ __('common.nav.my_pastes') }}</a></li>
<li><a href="{{ route('user.show', ['username' => $me['username']]) }}">{{ __('common.nav.my_profile') }}</a></li>
@if ($siteMessages)
<li><a href="{{ url('/messages') }}">{{ __('common.nav.messages') }}</a></li>
@endif
<li><a href="{{ url('/friends') }}">{{ __('common.nav.friends') }}</a></li>
@if ($siteMessages)
<li><a href="{{ url('/groups') }}">{{ __('common.nav.groups') }}</a></li>
@endif
<li><a href="{{ url('/account/bookmarks') }}">{{ __('common.nav.saved') }}</a></li>
@if ($siteCrew !== null)
<li><a href="{{ url('/crew/'.$siteCrew) }}">{{ __('common.nav.my_crew') }}</a></li>
@endif
<li><a href="{{ url('/account') }}">{{ __('common.nav.settings') }}</a></li>
@if ($me['staff'])
<li><a href="{{ url('/admin') }}">{{ __('common.nav.moderation') }}</a></li>
@endif
<li class="sep" role="separator"></li>
<li><form method="post" action="{{ url('/logout') }}" data-clear-drafts data-nav="reload">@csrf<button type="submit" class="linkish">{{ __('common.nav.logout') }}</button></form></li>
</x-menu>
</li>
@endif
</ul>
</nav>
@unless ($compactHeader)
</div>
@endunless
</header>
<main id="main" tabindex="-1" data-modules="{{ implode(',', $siteModules) }}" data-class="{{ $pageClass }}" @if ($siteTabs !== null) data-tabs="{{ $siteTabs }}" @endif>
@include('layouts.partials.main')
</main>
<footer class="site-foot">
<ul class="foot-line foot-stats"><li><span>doxland</span>@if (($siteStats ?? null) !== null) <span>{{ trans_choice('common.footer.pastes', $siteStats['active'], ['count' => Format::number($siteStats['active'])]) }}</span> <span>{{ trans_choice('common.footer.today', $siteStats['today'], ['count' => Format::number($siteStats['today'])]) }}</span>@endif</li></ul>
<ul class="foot-line">
<li><a href="{{ route('tos') }}">[&nbsp;{{ __('common.footer.terms') }}&nbsp;]</a></li>
<li><a href="{{ url('/rules') }}">[&nbsp;{{ __('common.footer.rules') }}&nbsp;]</a></li>
<li><a href="{{ route('privacy') }}">[&nbsp;{{ __('common.footer.privacy') }}&nbsp;]</a></li>
<li><a href="{{ route('contact') }}">[&nbsp;{{ __('common.footer.contact') }}&nbsp;]</a></li>
<li><a href="{{ url('/ranks') }}">[&nbsp;{{ __('common.footer.ranks') }}&nbsp;]</a></li>
@if ($siteChannel !== null)
<li><a href="https://t.me/{{ $siteChannel }}" rel="noopener noreferrer">[&nbsp;{{ __('common.footer.telegram') }}&nbsp;]</a></li>
@endif
@if ($siteOnion !== null)
<li><a href="{{ route('onion') }}">[&nbsp;{{ __('common.footer.onion') }}&nbsp;]</a></li>
@endif
</ul>
<ul class="foot-line">
<li class="foot-label">{{ __('common.footer.developers') }}</li>
<li><a href="{{ route('docs.api') }}">[&nbsp;{{ __('common.footer.api') }}&nbsp;]</a></li>
<li><a href="{{ route('docs.cli') }}">[&nbsp;{{ __('common.footer.cli') }}&nbsp;]</a></li>
<li><a href="{{ route('verify') }}">[&nbsp;{{ __('common.footer.verify') }}&nbsp;]</a></li>
<li><a href="{{ route('stats') }}">[&nbsp;{{ __('common.footer.stats') }}&nbsp;]</a></li>
</ul>
<ul class="foot-line foot-prefs">
<li class="foot-group">{{ __('common.footer.language') }} <bdi lang="{{ $siteLang }}">{{ $siteLocaleName }}</bdi> <a href="{{ route('language.show') }}">[&nbsp;{{ __('common.footer.change') }}&nbsp;]</a></li>
@if ($siteForms)
<li class="foot-group">{{ __('common.footer.theme') }}@foreach ($prefs['themes'] as $siteTheme) <form method="post" action="{{ url('/prefs/theme') }}" data-theme-form>@csrf<input type="hidden" name="return_to" value="{{ $sitePath }}"><button type="submit" name="theme" value="{{ $siteTheme }}" class="linkish" aria-pressed="{{ $siteTheme === $prefs['theme'] ? 'true' : 'false' }}">[&nbsp;{{ __('common.themes.'.$siteTheme) }}&nbsp;]</button></form>@endforeach</li>
@endif
<li><a href="{{ url('/keyboard') }}">[&nbsp;{{ __('common.footer.keyboard') }}&nbsp;]</a></li>
</ul>
</footer>
</div>
<div id="toasts" role="status" aria-live="polite" aria-atomic="true"></div>
<div class="nav-progress" aria-hidden="true"></div>
<p id="nav-status" class="sr-only" role="status" aria-live="polite"></p>
@if ($shell->nav)
<template id="doxland-head-full">@include('layouts.partials.head-parts', ['headVariant' => 'full'])<div class="navs" data-head-navs></div></template>
<template id="doxland-head-compact">@include('layouts.partials.head-parts', ['headVariant' => 'compact'])</template>
@endif
<script type="application/json" id="doxland-i18n" nonce="{{ Vite::cspNonce() }}">{{ $siteClient ?? new HtmlString(SiteComposer::EMPTY_CATALOG) }}</script>
<script type="application/json" id="doxland-me" nonce="{{ Vite::cspNonce() }}">{{ JsonScript::encode($me) }}</script>
<script type="application/json" id="doxland-prefs" nonce="{{ Vite::cspNonce() }}">{{ JsonScript::encode($prefs) }}</script>
</body>
</html>
@endif
