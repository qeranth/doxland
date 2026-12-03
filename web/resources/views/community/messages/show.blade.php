@use('App\View\NameRef')
@extends('layouts.site')
@php
    $dmWith = NameRef::from($with ?? null);
    $dmUuid = '/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/';
    $dmRaw = data_get($conv ?? null, 'state');
    $dmMine = data_get($conv ?? null, 'mine') === true;
    $dmState = match (true) {
        $dmRaw === 'request' && $dmMine => 'requested',
        $dmRaw === 'request' => 'request',
        in_array($dmRaw, ['declined', 'closed'], true) => 'closed',
        default => 'open',
    };
    $dmMuted = data_get($conv ?? null, 'muted') === true;
    $dmConv = data_get($conv ?? null, 'id');
    $dmConv = is_string($dmConv) && preg_match($dmUuid, $dmConv) === 1 ? $dmConv : '';
    $dmMe = is_string($me ?? null) && preg_match($dmUuid, $me) === 1 ? $me : '';
    $dmWithId = is_string($withId ?? null) && preg_match($dmUuid, $withId) === 1 ? $withId : '';
    $dmCanSend = ($canSend ?? false) === true;
    $dmFirst = ($first ?? null) === 'request' && $dmConv === '';
    $dmPage = in_array($state ?? null, ['ready', 'waiting', 'closed', 'request', 'cannot'], true) ? $state : 'cannot';
    $dmTyped = is_string($username ?? null) && preg_match('/\A[a-z0-9_]{3,24}\z/', $username) === 1 ? $username : ($dmWith?->username ?? '');
    $dmName = $dmWith?->username ?? $dmTyped;
    $dmLines = [
        'setting_up' => __('community.messages.setting_up'),
        'waiting' => __('community.messages.waiting', ['name' => $dmName]),
        'photos_later' => __('community.messages.photos_later', ['name' => $dmName]),
        'offline' => __('community.messages.offline'),
        'too_fast' => __('community.messages.too_fast'),
        'photos_uploading' => __('community.messages.photos_uploading'),
        'device_removed' => __('community.messages.device_removed'),
        'devices_full' => __('community.messages.devices_full'),
        'new_account' => __('community.messages.new_account'),
        'off' => __('community.messages.off'),
    ];
@endphp

@section('title', $dmName !== '' ? $dmName : __('community.messages.title'))
@section('robots', 'noindex, nofollow')

@if ($dmPage !== 'cannot' && $dmWith !== null)
@section('modules', 'messages')
@endif

@section('content')
@if ($dmPage === 'cannot' || $dmWith === null)
<div class="panel cm-page dm-page" data-messages data-state="cannot">
<h2><bdi>{{ $dmTyped !== '' ? $dmTyped : __('community.messages.title') }}</bdi></h2>
<p>{{ __('community.messages.cannot_name', ['name' => $dmTyped]) }}</p>
<p class="dm-back"><a href="{{ url('/messages') }}">[&nbsp;{{ __('community.messages.back') }}&nbsp;]</a></p>
</div>
@else
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
<div class="panel cm-page dm-page dm-conv" data-messages data-state="{{ $dmPage }}" data-me="{{ $dmMe }}" data-with="{{ $dmWithId }}" data-with-name="{{ $dmWith->username }}" data-conv="{{ $dmConv }}" @if ($dmCanSend) data-can-send @endif @if ($dmFirst) data-first="request" @endif>
<p class="dm-back"><a href="{{ url('/messages') }}">{{ __('community.messages.back') }}</a></p>
<div class="dm-top">
<h2 data-dm-name><x-name :user="$dmWith" context="dm" :link="false" /></h2>
<x-menu :label="__('common.menu.more')">
<li><a href="{{ route('user.show', ['username' => $dmWith->username]) }}">{{ __('community.messages.view_profile') }}</a></li>
<li class="js-only"><button type="button" class="linkish" data-dm-safety>{{ __('community.messages.safety_number') }}</button></li>
<li><form method="post" action="{{ url('/messages/'.$dmWith->username.'/'.($dmMuted ? 'unmute' : 'mute')) }}">@csrf<button type="submit" class="linkish" aria-pressed="{{ $dmMuted ? 'true' : 'false' }}">{{ $dmMuted ? __('community.messages.unmute') : __('community.messages.mute') }}</button></form></li>
<li><a href="{{ url('/messages/'.$dmWith->username.'/report') }}">{{ __('community.messages.report') }}</a></li>
<li><form method="post" action="{{ route('user.block', ['username' => $dmWith->username]) }}">@csrf<input type="hidden" name="confirm" value="1"><button type="submit" class="linkish danger" data-confirm="{{ __('public.profile.block_confirm', ['name' => $dmWith->username]) }}">{{ __('community.messages.block') }}</button></form></li>
<li class="sep" role="separator"></li>
<li><form method="post" action="{{ url('/messages/'.$dmWith->username.'/delete') }}">@csrf<input type="hidden" name="confirm" value="1"><button type="submit" class="linkish danger" data-confirm="{{ __('community.messages.delete_confirm') }}">{{ __('community.messages.delete') }}</button></form></li>
</x-menu>
</div>
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
<ol class="dm-thread" aria-label="{{ __('community.messages.title') }}" aria-live="polite" data-dm-thread data-user-content></ol>
@if ($dmState === 'request')
<div class="dm-request">
<p>{{ __('community.messages.request_note') }}</p>
<div class="actions">
<form method="post" action="{{ url('/messages/'.$dmWith->username.'/accept') }}">@csrf<x-button :primary="true">{{ __('community.messages.accept') }}</x-button></form>
<form method="post" action="{{ url('/messages/'.$dmWith->username.'/decline') }}">@csrf<input type="hidden" name="confirm" value="1"><x-button>{{ __('community.messages.decline') }}</x-button></form>
<form method="post" action="{{ route('user.block', ['username' => $dmWith->username]) }}">@csrf<input type="hidden" name="confirm" value="1"><x-button :danger="true">{{ __('community.messages.block') }}</x-button></form>
<a href="{{ url('/messages/'.$dmWith->username.'/report') }}">[&nbsp;{{ __('community.messages.report') }}&nbsp;]</a>
</div>
</div>
@elseif ($dmPage === 'closed')
<p class="meta" role="status">{{ __('community.messages.closed') }}</p>
@elseif ($dmPage === 'request')
<p class="meta" role="status">{{ __('community.messages.request_waiting') }}</p>
@elseif ($dmCanSend || $dmPage === 'waiting')
@include('community.messages.partials.composer', ['composeLines' => $dmLines, 'composeShown' => $dmPage === 'waiting' ? ['waiting', 'photos_later'] : [], 'composePhotos' => $dmPage !== 'waiting', 'composeField' => __('community.messages.field'), 'composeQueued' => $dmName])
@endif
</div>
@endif
@endsection
