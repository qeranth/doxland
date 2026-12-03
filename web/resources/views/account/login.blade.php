@extends('layouts.site')

@section('title', __('account.login.title'))

@section('modules', 'account')

@php
    $legacy = ($legacyUpgrade ?? false) === true;
@endphp

@section('content')
<div class="panel panel-narrow acct-auth">
<h2>{{ __('account.login.title') }}</h2>
@if ($errors->has('login'))
<x-notice type="error" id="login-error">{{ $errors->first('login') }}</x-notice>
@elseif ($legacy)
<x-notice type="info" id="login-error">{{ __('account.login.legacy_upgrade') }}</x-notice>
@endif
<form method="post" action="{{ route('login.store') }}" class="pform" data-account-keys="login" data-nav="reload">
@csrf
<input type="hidden" name="password_proof" value="">
@if ($legacy)
<input type="hidden" name="legacy_upgrade" value="1">
<input type="hidden" name="vault_wrap" value="">
@if (is_string($legacyUser ?? null))
<input type="hidden" name="user_id" value="{{ $legacyUser }}">
@endif
@endif
<div class="fields">
<label for="username">{{ __('account.login.username') }}</label>
<div class="ctl"><input type="text" id="username" name="username" required maxlength="64" autocomplete="username" autocapitalize="off" spellcheck="false" dir="ltr" value="{{ old('username') }}" @if ($errors->has('login')) aria-invalid="true" aria-describedby="login-error" @elseif ($legacy) aria-describedby="login-error" @endif></div>
<label for="password">{{ __('account.login.password') }}</label>
<div class="ctl"><input type="password" id="password" required maxlength="1024" autocomplete="current-password" data-account-password @if ($legacy) autofocus @endif @if ($errors->has('login')) aria-invalid="true" aria-describedby="login-error" @elseif ($legacy) aria-describedby="login-error" @endif></div>
@include('account.partials.account-keys', ['submit' => __('account.login.submit')])
</div>
</form>
@if (($passkeyOptions ?? null) !== null)
@include('account.partials.passkey-panel', ['options' => $passkeyOptions, 'action' => route('login.passkey'), 'or' => __('account.login.or'), 'purpose' => 'login', 'label' => __('account.login.passkey.submit'), 'hint' => __('account.login.passkey.hint')])
@endif
<p class="aside">{{ __('account.login.no_account') }} <a href="{{ route('register') }}">[&nbsp;{{ __('account.login.register') }}&nbsp;]</a></p>
</div>
@endsection
