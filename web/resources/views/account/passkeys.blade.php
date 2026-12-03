@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')

@php
    $withStepUp = ($stepupOptions ?? null) !== null;
@endphp

@section('title', __('account.passkeys.title'))

@section('modules', 'account')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'passkeys'])
@include('account.partials.stepup-island')
<h3>{{ __('account.passkeys.title') }}</h3>
<p>{{ __('account.passkeys.text') }}</p>
@foreach (['passkey', 'code', 'name'] as $key)
@if ($errors->has($key))
<x-notice type="error">{{ $errors->first($key) }}</x-notice>
@endif
@endforeach
@if ($recoveryCodes !== [])
<fieldset class="zone zone-ok">
<legend><h3>{{ __('account.two_factor.recovery_new_title') }}</h3></legend>
<x-notice type="ok">{{ __('account.passkeys.recovery_new') }}</x-notice>
<ol class="codes" id="recovery-codes" dir="ltr">
@foreach ($recoveryCodes as $code)
<li><code>{{ $code }}</code></li>
@endforeach
</ol>
<p class="acts"><button type="button" class="linkish" data-copy="#recovery-codes" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('account.two_factor.copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button><span class="hint">{{ trans_choice('account.two_factor.recovery_shown', count($recoveryCodes), ['count' => Format::number(count($recoveryCodes))]) }}</span></p>
</fieldset>
@endif
@if ($passkeys !== [])
<ol class="acct-rows acct-keys" aria-label="{{ __('account.passkeys.title') }}">
@foreach ($passkeys as $index => $passkey)
<li>
<p class="acct-ptitle"><bdi>{{ $passkey->name }}</bdi>@if ($passkey->suspendedAt !== null) <span class="tag-danger">{{ __('account.passkeys.suspended') }}</span>@endif</p>
<p class="acct-pmeta">{{ $passkey->backupEligible ? __('account.passkeys.synced') : __('account.passkeys.device_bound') }} · {{ Format::rich('account.passkeys.line', ['created' => When::html($passkey->createdAt), 'used' => $passkey->lastUsedAt !== null ? When::html($passkey->lastUsedAt) : __('account.passkeys.never')]) }} · {{ $passkey->passwordless ? __('account.passkeys.passwordless_on') : __('account.passkeys.passwordless_off') }}</p>
<div class="row-acts">
@if ($passkey->suspendedAt === null)
<form method="post" action="{{ route('account.passkeys.rename', ['uuid' => $passkey->id]) }}" class="inline-act">@csrf<input type="text" name="name" required maxlength="64" value="{{ $passkey->name }}" autocomplete="off" aria-label="{{ __('account.passkeys.rename_label', ['name' => $passkey->name]) }}"><button type="submit" class="linkish">[&nbsp;{{ __('account.passkeys.rename') }}&nbsp;]</button></form>
@if ($passkey->discoverable)
<form method="post" action="{{ route('account.passkeys.passwordless', ['uuid' => $passkey->id]) }}" class="inline-act">@csrf<input type="hidden" name="passwordless" value="{{ $passkey->passwordless ? '0' : '1' }}"><button type="submit" class="linkish">[&nbsp;{{ $passkey->passwordless ? __('account.passkeys.passwordless_disable') : __('account.passkeys.passwordless_enable') }}&nbsp;]</button></form>
@else
<span class="meta">{{ __('account.passkeys.not_discoverable') }}</span>
@endif
@else
<span class="meta">{{ __('account.passkeys.suspended_hint') }}</span>
@endif
@if ($removable[$index] ?? false)
<form method="post" action="{{ route('account.passkeys.destroy', ['uuid' => $passkey->id]) }}" class="inline-act" @if ($withStepUp) data-passkey-stepup="doxland-stepup-options" @endif>@csrf<input type="hidden" name="confirm" value="1"><input type="text" name="code" maxlength="32" autocomplete="one-time-code" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input" placeholder="{{ __('account.passkeys.code_placeholder') }}" aria-label="{{ __('account.passkeys.delete_code_label', ['name' => $passkey->name]) }}">@if ($withStepUp)<input type="hidden" name="stepup_response" value=""><button type="button" class="linkish" data-stepup-start hidden>[&nbsp;{{ __('account.stepup.use_passkey') }}&nbsp;]</button>@endif<button type="submit" class="linkish danger" data-confirm="{{ __('account.passkeys.delete_confirm', ['name' => $passkey->name]) }}">[&nbsp;{{ __('account.passkeys.delete') }}&nbsp;]</button><span class="status" data-stepup-status aria-live="polite"></span></form>
@else
<span class="meta">{{ __('account.passkeys.last_factor') }}</span>
@endif
</div>
</li>
@endforeach
</ol>
<p class="hint">{{ __('account.passkeys.delete_hint') }}</p>
@else
<x-empty :text="__('account.passkeys.none')" />
@endif
<h3>{{ __('account.passkeys.register_title') }}</h3>
@if ($atLimit)
<p class="meta">{{ __('account.passkeys.limit', ['max' => Format::number($max)]) }}</p>
@elseif ($passkeyOptions !== null)
<noscript><p class="notice notice-error">[!] {{ __('account.passkeys.nojs') }}</p></noscript>
<div data-passkey-panel hidden>
<script type="application/json" id="doxland-passkey-options">{{ $passkeyOptions }}</script>
<form method="post" action="{{ route('account.passkeys') }}" class="pform" data-passkey="register" data-nav="reload" @if ($withStepUp) data-passkey-stepup="doxland-stepup-options" @endif>
@csrf
<input type="hidden" name="passkey_response" value="">
<div class="fields">
<label for="passkey-name">{{ __('account.passkeys.name') }}</label>
<div class="ctl">
<input type="text" id="passkey-name" name="name" required maxlength="64" autocomplete="off" aria-describedby="passkey-name-hint">
<span class="hint" id="passkey-name-hint">{{ __('account.passkeys.name_hint') }}</span>
</div>
<div class="after"><label class="check"><input type="checkbox" name="passwordless" value="1" data-passkey-passwordless>{{ __('account.passkeys.passwordless_box') }}</label> <span class="hint">{{ __('account.passkeys.passwordless_hint') }}</span></div>
@if ($twoFactorOn)
<label for="passkey-code">{{ __('account.two_factor.code') }}</label>
<div class="ctl">
<input type="text" id="passkey-code" name="code" maxlength="32" autocomplete="one-time-code" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input" aria-describedby="passkey-code-hint">
<span class="hint" id="passkey-code-hint">{{ __('account.passkeys.code_hint') }}</span>
</div>
@include('account.partials.stepup')
@endif
<div class="after acts"><x-button type="button" data-passkey-start>{{ __('account.passkeys.register') }}</x-button><span class="status" data-passkey-status aria-live="polite"></span></div>
</div>
</form>
</div>
@endif
<p class="hint">{{ __('account.passkeys.rules') }}</p>
</div>
@endsection
