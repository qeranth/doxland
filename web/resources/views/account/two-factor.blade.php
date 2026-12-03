@use('App\Auth\TwoFactorState')
@use('App\View\Passkeys')
@use('App\View\Format')
@extends('layouts.site')

@section('title', __('account.two_factor.title'))

@section('modules', 'account')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'two_factor'])
@include('account.partials.stepup-island')
<h3>{{ __('account.two_factor.title') }}</h3>
<p>{{ __('account.two_factor.intro') }}</p>
@if ($user->isStaff())
<x-notice type="info">{{ __('account.two_factor.staff_required') }}</x-notice>
@endif
<p class="status-line">{{ __('account.two_factor.status') }}: @include('account.partials.two-factor-state', ['state' => $state])</p>
@if (Passkeys::offered())
<p class="meta">{{ __('account.two_factor.passkeys_hint') }} <a href="{{ route('account.passkeys') }}">[&nbsp;{{ __('account.nav.passkeys') }}&nbsp;]</a></p>
@endif
@if ($errors->has('code'))
<x-notice type="error" id="code-error">{{ $errors->first('code') }}</x-notice>
@endif
@if ($recoveryCodes !== [])
<fieldset class="zone zone-ok">
<legend><h3>{{ __('account.two_factor.recovery_new_title') }}</h3></legend>
<x-notice type="ok">{{ __('account.two_factor.recovery_new') }}</x-notice>
<ol class="codes" id="recovery-codes" dir="ltr">
@foreach ($recoveryCodes as $code)
<li><code>{{ $code }}</code></li>
@endforeach
</ol>
<p class="acts"><button type="button" class="linkish" data-copy="#recovery-codes" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('account.two_factor.copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button><span class="hint">{{ trans_choice('account.two_factor.recovery_shown', count($recoveryCodes), ['count' => Format::number(count($recoveryCodes))]) }}</span></p>
</fieldset>
@endif
@if ($state === TwoFactorState::Off)
<h3>{{ __('account.two_factor.setup_title') }}</h3>
<ol class="steps">
<li>{{ __('account.two_factor.step_password') }}</li>
<li>{{ __('account.two_factor.step_scan') }}</li>
<li>{{ __('account.two_factor.step_confirm') }}</li>
</ol>
<form method="post" action="{{ route('account.2fa.enable') }}" class="pform">
@csrf
<div class="acts"><x-button primary>{{ __('account.two_factor.enable') }}</x-button></div>
</form>
@elseif ($state === TwoFactorState::Pending)
<h3>{{ __('account.two_factor.setup_title') }}</h3>
@if ($manualKey !== null)
<div class="totp">
<div class="totp-qr"><img class="qr" src="{{ route('account.2fa.qr') }}" width="240" height="240" alt="{{ __('account.two_factor.qr_alt') }}"></div>
<ol class="steps totp-steps">
<li>{{ __('account.two_factor.scan') }}</li>
<li>
<span id="totp-key-label">{{ __('account.two_factor.manual_key') }}</span>
<code class="secret totp-key" id="totp-key" dir="ltr" aria-labelledby="totp-key-label">{{ $manualKey }}</code>
<span class="copy-source" id="totp-secret" hidden>{{ str_replace(' ', '', $manualKey) }}</span>
<span class="acts"><button type="button" class="linkish" data-copy="#totp-secret" hidden><span class="w-set"><span data-label="copy">[&nbsp;{{ __('account.two_factor.copy') }}&nbsp;]</span><span data-label="copied" aria-hidden="true">[&nbsp;{{ __('common.feedback.copied') }}&nbsp;]</span></span></button><span class="hint">{{ __('account.two_factor.manual_hint') }}</span></span>
</li>
<li>
<form method="post" action="{{ route('account.2fa.confirm') }}" class="pform">
@csrf
<div class="fields">
<label for="code">{{ __('account.two_factor.code') }}</label>
<div class="ctl"><input type="text" id="code" name="code" required inputmode="numeric" pattern="[0-9 ]{6,7}" maxlength="7" autocomplete="one-time-code" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input" aria-describedby="code-hint @if ($errors->has('code')) code-error @endif" @if ($errors->has('code')) aria-invalid="true" @endif><span class="hint" id="code-hint">{{ __('account.two_factor.code_hint') }}</span></div>
<div class="after acts"><x-button primary>{{ __('account.two_factor.confirm') }}</x-button></div>
</div>
</form>
</li>
</ol>
</div>
@else
<p>{{ __('account.two_factor.reauth_to_continue') }}</p>
<form method="post" action="{{ route('account.2fa.enable') }}" class="pform">
@csrf
<div class="acts"><x-button>{{ __('account.two_factor.confirm_password') }}</x-button></div>
</form>
@endif
<form method="post" action="{{ route('account.2fa.disable') }}" class="pform">
@csrf
<div class="acts"><x-button data-confirm="{{ __('account.two_factor.cancel_setup_confirm') }}">{{ __('account.two_factor.cancel_setup') }}</x-button><span class="hint">{{ __('account.two_factor.cancel_setup_hint') }}</span></div>
</form>
@else
<h3>{{ __('account.two_factor.recovery_title') }}</h3>
<p>{{ __('account.two_factor.recovery_text') }} <span @class(['tag-danger' => $remaining <= 2])>{{ trans_choice('account.two_factor.recovery_remaining', $remaining, ['count' => Format::number($remaining)]) }}</span></p>
<form method="post" action="{{ route('account.2fa.recovery') }}" class="pform" @if (($stepupOptions ?? null) !== null) data-passkey-stepup="doxland-stepup-options" @endif>
@csrf
<div class="fields">
<label for="recovery-code">{{ __('account.two_factor.code') }}</label>
<div class="ctl"><input type="text" id="recovery-code" name="code" @if (($stepupOptions ?? null) === null) required @endif maxlength="32" autocomplete="one-time-code" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input" aria-describedby="recovery-hint"><span class="hint" id="recovery-hint">{{ __('account.two_factor.recovery_regenerate_hint') }}</span></div>
@include('account.partials.stepup')
<div class="after acts"><x-button data-confirm="{{ __('account.two_factor.recovery_regenerate_confirm') }}">{{ __('account.two_factor.recovery_regenerate') }}</x-button></div>
</div>
</form>
@if ($canDisable)
<fieldset class="zone zone-danger">
<legend><h3>{{ __('account.two_factor.disable_title') }}</h3></legend>
<p class="hint">{{ __('account.two_factor.disable_warning') }}</p>
<form method="post" action="{{ route('account.2fa.disable') }}" class="pform" @if (($stepupOptions ?? null) !== null) data-passkey-stepup="doxland-stepup-options" @endif>
@csrf
<div class="fields">
<label for="disable-code">{{ __('account.two_factor.code') }}</label>
<div class="ctl"><input type="text" id="disable-code" name="code" @if (($stepupOptions ?? null) === null) required @endif maxlength="32" autocomplete="one-time-code" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input" aria-describedby="disable-hint"><span class="hint" id="disable-hint">{{ __('account.two_factor.disable_hint') }}</span></div>
@include('account.partials.stepup')
<div class="after acts"><x-button danger data-confirm="{{ __('account.two_factor.disable_confirm') }}">{{ __('account.two_factor.disable') }}</x-button></div>
</div>
</form>
</fieldset>
@elseif ($user->isStaff())
<p class="hint">{{ __('account.two_factor.staff_last_factor') }}</p>
@endif
@endif
</div>
@endsection
