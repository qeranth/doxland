@extends('layouts.site')

@section('title', __('account.login.two_factor_title'))

@section('modules', 'account')

@php
    $withApp = ($hasTotp ?? true) === true;
    $codeError = $errors->has('code');
@endphp

@section('content')
<div class="panel panel-narrow acct-auth" data-sign-in-step>
<h2>{{ __('account.login.two_factor_title') }}</h2>
<p>{{ $withApp ? __('account.login.two_factor_text') : __('account.login.two_factor_text_recovery') }}</p>
<x-field-error id="code-error" :messages="$errors->get('code')" />
@if ($withApp)
<form method="post" action="{{ route('login.2fa.store') }}" class="pform" data-nav="reload">
@csrf
<div class="fields">
<label for="code">{{ __('account.login.code') }}</label>
<div class="ctl"><input type="text" id="code" name="code" required inputmode="numeric" pattern="[0-9 ]{6,7}" maxlength="7" autocomplete="one-time-code" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input acct-otp" @if ($codeError) aria-invalid="true" aria-describedby="code-error" @endif autofocus></div>
<div class="after acts"><x-button primary>{{ __('account.login.verify') }}</x-button></div>
</div>
</form>
@endif
<details class="more" @if (! $withApp) open @endif>
<summary>[&nbsp;{{ __('account.login.recovery') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<form method="post" action="{{ route('login.2fa.store') }}" class="pform" data-nav="reload">
@csrf
<div class="fields">
<label for="recovery-code">{{ __('account.login.recovery_code') }}</label>
<div class="ctl">
<input type="text" id="recovery-code" name="code" required maxlength="32" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input" aria-describedby="recovery-hint" @if (! $withApp) autofocus @endif>
<span class="hint" id="recovery-hint">{{ __('account.login.code_hint') }}</span>
</div>
<div class="after acts">@if ($withApp)<x-button>{{ __('account.login.verify') }}</x-button>@else<x-button primary>{{ __('account.login.verify') }}</x-button>@endif</div>
</div>
</form>
</div>
</details>
@if (($passkeyOptions ?? null) !== null)
@include('account.partials.passkey-panel', ['options' => $passkeyOptions, 'action' => route('login.2fa.passkey'), 'or' => __('account.login.or'), 'purpose' => 'second-factor', 'label' => __('account.login.passkey.second'), 'hint' => __('account.login.passkey.second_hint')])
@endif
<p class="hint">{{ __('account.login.two_factor_window') }} <a href="{{ route('login') }}">[&nbsp;{{ __('account.login.start_over') }}&nbsp;]</a></p>
</div>
@endsection
