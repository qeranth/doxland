@use('App\View\Rows')
@use('App\View\When')
@use('App\View\Picks')
@extends('layouts.site')
@php
    $dmWho = in_array(data_get($settings ?? null, 'who'), ['everyone', 'following', 'friends', 'nobody'], true) ? data_get($settings, 'who') : 'everyone';
    $dmDevices = [];
    foreach (Rows::items($devices ?? []) as $dmDevice) {
        $dmId = data_get($dmDevice, 'device');
        $dmDay = Picks::day(data_get($dmDevice, 'added_day'));
        if (is_string($dmId) && preg_match('/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/', $dmId) === 1 && $dmDay !== null) {
            $dmDevices[] = ['id' => $dmId, 'since' => $dmDay];
        }
    }
    $dmChoices = [
        'everyone' => ['name' => __('community.messages.who_everyone'), 'hint' => __('community.messages.who_everyone_hint')],
        'following' => ['name' => __('community.messages.who_following'), 'hint' => null],
        'friends' => ['name' => __('community.messages.who_friends'), 'hint' => null],
        'nobody' => ['name' => __('community.messages.who_nobody'), 'hint' => null],
    ];
@endphp

@section('title', __('community.messages.settings_title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'messages')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
<div class="panel">
@include('account.partials.head', ['section' => 'messages'])
<h3>{{ __('community.messages.settings_title') }}</h3>
<form method="post" action="{{ url('/account/messages') }}" class="pform">
@csrf
<fieldset class="who radios-cards" @if ($errors->has('who')) aria-describedby="who-error" @endif>
<legend>{{ __('community.messages.who') }}</legend>
<div class="cards">
@foreach ($dmChoices as $dmValue => $dmChoice)
<label class="card"><input type="radio" name="who" value="{{ $dmValue }}" @checked($dmWho === $dmValue) @if ($loop->first) id="who" @endif><span class="card-name">{{ $dmChoice['name'] }}</span>@if ($dmChoice['hint'] !== null)<span class="card-hint">{{ $dmChoice['hint'] }}</span>@endif</label>
@endforeach
</div>
<x-field-error id="who-error" :messages="$errors->get('who')" />
</fieldset>
<p class="hint">{{ __('community.messages.history') }}</p>
<div class="acts"><x-button :primary="true">{{ __('account.profile.save') }}</x-button></div>
</form>
<h3>{{ __('community.messages.devices') }}</h3>
@if ($dmDevices === [])
<p class="meta">{{ __('community.messages.new_device') }}</p>
@else
<ul class="acct-rows dm-devices" data-dm-devices>
@foreach ($dmDevices as $dmDevice)
<li class="acct-line" data-device="{{ $dmDevice['id'] }}" data-this="{{ __('community.messages.this_device', ['date' => When::date($dmDevice['since'])]) }}"><span data-device-label>{{ __('community.messages.device', ['date' => When::date($dmDevice['since'])]) }}</span>
<form method="post" action="{{ url('/account/messages/devices/'.$dmDevice['id'].'/remove') }}" class="inline-act">@csrf<input type="hidden" name="confirm" value="1"><button type="submit" class="linkish danger" data-confirm="{{ __('community.messages.remove_device_confirm') }}">[&nbsp;{{ __('community.messages.remove_device') }}&nbsp;]</button></form></li>
@endforeach
</ul>
@endif
<div class="actions dm-device-acts js-only">
<button type="button" class="linkish" data-dm-forget data-confirm="{{ __('community.messages.forget_confirm') }}">[&nbsp;{{ __('community.messages.forget') }}&nbsp;]</button>
<button type="button" class="linkish danger" data-dm-reset data-confirm="{{ __('community.messages.reset_confirm') }}">[&nbsp;{{ __('community.messages.reset_keys') }}&nbsp;]</button>
</div>
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
</div>
@endsection
