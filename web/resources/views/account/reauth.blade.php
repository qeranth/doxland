@extends('layouts.site')

@section('title', __('account.reauth.title'))

@section('modules', 'account')

@section('content')
<div class="panel panel-narrow acct-auth">
<h2>{{ __('account.reauth.title') }}</h2>
<p>{{ __('account.reauth.text') }}</p>
<form method="post" action="{{ route('account.reauth.store') }}" class="pform" data-account-keys="reauth" data-nav="reload">
@csrf
<input type="hidden" name="password_proof" value="">
<div class="fields">
<label for="password">{{ __('account.reauth.password') }}</label>
<div class="ctl">
<input type="password" id="password" required maxlength="1024" autocomplete="current-password" autofocus data-account-password @if ($errors->has('password')) aria-invalid="true" aria-describedby="password-error" @endif>
<x-field-error id="password-error" :messages="$errors->get('password')" />
</div>
@include('account.partials.account-keys', ['submit' => __('account.reauth.submit'), 'cancel' => $intended])
</div>
</form>
@if (($passkeyOptions ?? null) !== null)
@include('account.partials.passkey-panel', ['options' => $passkeyOptions, 'action' => route('account.reauth.passkey'), 'or' => __('account.reauth.or'), 'purpose' => 'reauth', 'label' => __('account.reauth.passkey.submit')])
@endif
</div>
@endsection
