@use('App\View\Format')
@use('App\View\When')
@use('App\View\Panel\NotificationTypes')
@use('App\View\Theme')
@extends('layouts.site')

@section('title', __('account.title'))

@php
    $pastes = $blocks['pastes'] ?? null;
    $profile = $blocks['profile'] ?? null;
    $notify = $blocks['notifications'] ?? null;
    $security = $blocks['security'] ?? null;
    $telegram = $blocks['telegram'] ?? null;
    $rankBlock = $blocks['rank'] ?? null;
    $total = count(NotificationTypes::ALL);
    $chosenLocale = array_key_exists($user->locale, $locales) ? $user->locale : app()->getLocale();
    $themes = $prefs['themes'];
    $theme = in_array($prefs['theme'], $themes, true) ? $prefs['theme'] : 'classic';
@endphp

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'overview'])
<div class="acct-grid">
<x-panel.block :title="__('account.overview.pastes')" id="acct-pastes" :available="$pastes !== null">
@if ($pastes !== null)
<p class="acct-line"><span>{{ trans_choice('account.overview.paste_count', $pastes['pastes'], ['count' => Format::number($pastes['pastes'])]) }} · {{ trans_choice('account.overview.saved_count', $pastes['saved'], ['count' => Format::number($pastes['saved'])]) }} · {{ trans_choice('account.overview.collection_count', $pastes['collections'], ['count' => Format::number($pastes['collections'])]) }}</span> <a href="{{ route('account.pastes') }}">[&nbsp;{{ __('account.overview.open') }}&nbsp;]</a></p>
@endif
</x-panel.block>
<x-panel.block :title="__('account.overview.profile')" id="acct-profile" :available="$profile !== null">
@if ($profile !== null)
<p class="acct-line"><span>{{ __('account.overview.bio', ['state' => __('account.showcase.bio_states.'.$profile['bio'])]) }} · {{ __('account.overview.banner', ['state' => __('account.showcase.bio_states.'.($profile['banner'] ?? 'none'))]) }}</span> <a href="{{ route('account.showcase') }}">[&nbsp;{{ __('account.overview.edit') }}&nbsp;]</a></p>
@endif
</x-panel.block>
<x-panel.block :title="__('account.overview.notifications')" id="acct-notifications" :available="$notify !== null">
@if ($notify !== null)
<p class="acct-line"><span>{{ __('account.overview.site_on', ['on' => Format::number(NotificationTypes::countSiteOn($notify->site)), 'total' => Format::number($total - count(NotificationTypes::TELEGRAM_ONLY))]) }} · @if ($notify->telegramLinked){{ __('account.overview.telegram_on', ['on' => Format::number(NotificationTypes::countOn($notify->telegram)), 'total' => Format::number($total)]) }}@else{{ __('account.overview.telegram_unlinked') }}@endif</span> <a href="{{ route('account.notifications') }}">[&nbsp;{{ __('account.overview.change') }}&nbsp;]</a></p>
@endif
</x-panel.block>
<x-panel.block :title="__('account.overview.security')" id="acct-security" :available="$security !== null">
@if ($security !== null)
<p class="acct-line"><span>{{ __('account.overview.security_2fa.'.$security['twoFactor']->value) }}</span> <a href="{{ route('account.2fa') }}">[&nbsp;{{ __('account.overview.security_2fa_action.'.$security['twoFactor']->value) }}&nbsp;]</a></p>
<p class="acct-line"><span>{{ trans_choice('account.overview.devices', $security['devices'], ['count' => Format::number($security['devices'])]) }}</span> <a href="{{ route('account.sessions') }}">[&nbsp;{{ __('account.overview.review') }}&nbsp;]</a></p>
@endif
</x-panel.block>
<x-panel.block :title="__('account.overview.telegram')" id="acct-telegram" :available="$telegram !== null">
@if ($telegram !== null)
<p class="acct-line"><span>{{ $telegram['linked'] ? __('account.overview.telegram_linked') : __('account.overview.telegram_not_linked') }}</span> <a href="{{ route('account.telegram') }}">[&nbsp;{{ $telegram['linked'] ? __('account.overview.manage') : __('account.overview.link') }}&nbsp;]</a></p>
@endif
</x-panel.block>
<x-panel.block :title="__('account.overview.rank')" id="acct-rank" :available="$rankBlock !== null">
@if ($rankBlock !== null)
@if ($rankBlock['rank'] !== null)
<p class="acct-line"><span>{{ __('public.ranks.tiers.'.$rankBlock['rank']) }}<x-rank-badge :rank="$rankBlock['rank']" />@if ($rankBlock['since'] !== null) <span class="meta">· {{ __('account.overview.rank_since', ['date' => When::date($rankBlock['since'])]) }}</span>@endif</span> <a href="{{ route('account.rank') }}">[&nbsp;{{ __('account.overview.details') }}&nbsp;]</a></p>
@else
<p class="acct-line"><span>{{ __('account.overview.no_rank') }}</span> <a href="{{ route('ranks') }}">[&nbsp;{{ __('account.overview.see_ranks') }}&nbsp;]</a></p>
@endif
@endif
</x-panel.block>
</div>
<section class="acct-prefs" aria-labelledby="acct-preferences">
<h3 id="acct-preferences">{{ __('account.overview.preferences') }}</h3>
<form method="post" action="{{ route('account.profile') }}" class="pform">
@csrf
<div class="fields">
<label for="locale">{{ __('account.profile.language') }}</label>
<div class="ctl">
<span class="select"><select id="locale" name="locale" aria-describedby="locale-hint @if ($errors->has('locale')) locale-error @endif" @if ($errors->has('locale')) aria-invalid="true" @endif>
@foreach ($locales as $locale)
<option value="{{ $locale->code }}" lang="{{ $locale->lang }}" dir="{{ $locale->dir }}" @selected($chosenLocale === $locale->code)>{{ $locale->native }}</option>
@endforeach
</select></span>
<x-field-error id="locale-error" :messages="$errors->get('locale')" />
<span class="hint" id="locale-hint">{{ __('account.profile.language_hint') }}</span>
</div>
<label for="theme">{{ __('account.profile.theme') }}</label>
<div class="ctl">
<span class="select"><select id="theme" name="theme" @if (count($themes) < count(Theme::ALL)) aria-describedby="theme-hint" @endif @if ($errors->has('theme')) aria-invalid="true" @endif>
@foreach ($themes as $key)
<option value="{{ $key }}" @selected($theme === $key)>{{ __('account.profile.themes.'.$key) }}</option>
@endforeach
</select></span>
<x-field-error :messages="$errors->get('theme')" />
@if (count($themes) < count(Theme::ALL))
<span class="hint" id="theme-hint">{{ __('account.profile.theme_rank') }} <a href="{{ route('ranks') }}">[&nbsp;{{ __('account.overview.see_ranks') }}&nbsp;]</a></span>
@endif
</div>
@include('account.partials.name-style')
<div class="after">
<input type="hidden" name="shortcuts" value="0">
<label class="check"><input type="checkbox" name="shortcuts" value="1" aria-describedby="shortcuts-hint" @checked($prefs['shortcuts'])>{{ __('account.overview.shortcuts') }}</label>
<span class="hint" id="shortcuts-hint">{{ __('account.overview.shortcuts_hint') }}</span>
</div>
<div class="after acts"><x-button primary>{{ __('account.profile.save') }}</x-button></div>
</div>
</form>
</section>
<section class="acct-leave" aria-labelledby="acct-leave">
<h3 id="acct-leave">{{ __('account.overview.leave') }}</h3>
<p class="acct-line"><span class="meta">{{ __('account.overview.leave_hint') }}</span> <a class="danger" href="{{ route('account.delete') }}">[&nbsp;{{ __('account.delete.submit') }}&nbsp;]</a></p>
</section>
</div>
@endsection
