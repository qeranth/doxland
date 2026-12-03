@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')

@section('title', __('account.telegram.title'))

@section('modules', 'account')

@php
    $deepLink = is_array($pending) && is_string($pending['deepLink'] ?? null) ? $pending['deepLink'] : null;
    $pendingSeconds = is_array($pending) && is_int($pending['secondsLeft'] ?? null) ? max(0, $pending['secondsLeft']) : 0;
    $pendingQr = is_array($pending) ? ($pending['qr'] ?? null) : null;
    $handle = $link->linked && $link->username !== null ? '@'.$link->username : null;
    $handleState = match (true) {
        ! $link->linked => null,
        $link->hidden => 'hidden',
        $link->handleShown => 'shown',
        $link->username === null => 'no_username',
        default => 'unconfirmed',
    };
    $waitingMinutes = $link->pending !== null ? intdiv(max(0, $link->pending->secondsLeft) + 59, 60) : 0;
    $pendingMinutes = intdiv($pendingSeconds + 59, 60);
@endphp

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'telegram'])
<h3>{{ __('account.telegram.title') }}</h3>
@if ($link->linked)
<p class="acct-line acct-tg-id">@if ($handle !== null)<bdi dir="ltr">{{ $handle }}</bdi>@else<span class="meta">{{ __('account.telegram.no_username') }}</span>@endif @if ($link->linkedAt !== null)<span class="meta">· {{ Format::rich('account.telegram.linked_line', ['when' => When::html($link->linkedAt)]) }} · {{ __('account.telegram.methods.'.($link->method === 'widget' ? 'widget' : 'deep_link')) }}</span>@endif</p>
<p class="actions"><a href="{{ route('account.notifications') }}">[&nbsp;{{ __('account.telegram.notifications') }}&nbsp;]</a></p>
<p class="acct-line">{{ __('account.telegram.in_channel', ['state' => __('account.telegram.handle_states.'.$handleState)]) }}</p>
@if ($handleState === 'unconfirmed' || $handleState === 'no_username')
<p class="hint">{{ __('account.telegram.handle_hints.'.$handleState) }}</p>
@endif
<form method="post" action="{{ route('account.telegram.visibility') }}" class="pform">
@csrf
<input type="hidden" name="hidden" value="{{ $link->hidden ? '0' : '1' }}">
<p class="hint">{{ $link->hidden ? __('account.telegram.show_hint') : __('account.telegram.hide_hint') }}</p>
<div class="acts"><x-button>{{ $link->hidden ? __('account.telegram.show') : __('account.telegram.hide') }}</x-button></div>
<x-field-error :messages="$errors->get('hidden')" />
</form>
<fieldset class="zone zone-danger">
<legend><h3>{{ __('account.telegram.unlink_title') }}</h3></legend>
<p class="hint">{{ __('account.telegram.unlink_hint') }}</p>
<form method="post" action="{{ route('account.telegram.unlink') }}" class="pform" data-nav="reload">
@csrf
<div class="acts"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('account.telegram.unlink_confirm') }}</label><x-button danger>{{ __('account.telegram.unlink') }}</x-button></div>
<x-field-error :messages="$errors->get('confirm')" />
</form>
</fieldset>
@else
<p>{{ __('account.telegram.intro') }}</p>
@if ($deepLink !== null)
<div class="tg-pending" data-telegram-pending data-state-url="{{ $stateUrl }}" data-seconds-left="{{ $pendingSeconds }}">
<p>{{ Format::rich('account.telegram.open_link') }}</p>
<code class="share-url" id="tg-deep-link" dir="ltr">{{ $deepLink }}</code>
<p class="actions"><a class="btn primary" href="{{ $deepLink }}" rel="noopener noreferrer">[&nbsp;{{ __('account.telegram.open_telegram') }}&nbsp;]</a> <button type="button" class="linkish" data-copy="#tg-deep-link" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('account.telegram.copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button></p>
@if ($pendingQr !== null)
<figure class="qr-box">
<pre class="qr" dir="ltr" aria-hidden="true">{{ $pendingQr->unicode() }}</pre>
<figcaption class="meta">{{ __('account.telegram.qr') }}</figcaption>
</figure>
@endif
<p class="meta" data-telegram-countdown>{{ trans_choice('account.telegram.expires', $pendingMinutes, ['count' => Format::number($pendingMinutes)]) }}</p>
<p class="status-line" data-telegram-status role="status">{{ __('account.telegram.auto') }}</p>
<p class="hint">{{ __('account.telegram.once') }}</p>
<noscript><p class="hint">{{ __('account.telegram.nojs') }} <a href="{{ route('account.telegram') }}">[&nbsp;{{ __('account.telegram.refresh') }}&nbsp;]</a></p></noscript>
</div>
@elseif ($link->pending !== null)
<x-notice type="info">{{ trans_choice('account.telegram.waiting', $waitingMinutes, ['count' => Format::number($waitingMinutes)]) }}</x-notice>
@endif
<form method="post" action="{{ route('account.telegram.link') }}" class="pform" data-nav="reload">
@csrf
<div class="acts">@if ($deepLink !== null)<x-button>{{ __('account.telegram.link_again') }}</x-button>@else<x-button primary>{{ $link->pending !== null ? __('account.telegram.link_again') : __('account.telegram.link') }}</x-button>@endif</div>
<p class="hint">{{ __('account.telegram.link_hint') }}</p>
</form>
@if ($widgetUrl !== null)
<p>{{ __('account.telegram.widget_intro') }} <a href="{{ $widgetUrl }}" rel="noopener noreferrer" data-telegram-widget-link>[&nbsp;{{ __('account.telegram.widget') }}&nbsp;]</a></p>
@endif
@endif
<details class="more">
<summary>[&nbsp;{{ __('account.telegram.about') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<ul class="list">
@foreach (__('account.telegram.facts') as $fact)
<li>{{ $fact }}</li>
@endforeach
</ul>
</div>
</details>
</div>
@endsection
