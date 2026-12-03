@extends('layouts.site')

@section('title', __('account.password.title'))

@section('modules', 'account')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'password'])
@include('account.partials.keyring-island')
<h3>{{ __('account.password.title') }}</h3>
<p class="hint">{{ __('account.password.text') }}</p>
<form method="post" action="{{ route('account.password.update') }}" class="pform" data-account-keys="password" data-nav="reload">
@csrf
<input type="hidden" name="current_password_proof" value="">
<input type="hidden" name="new_password_proof" value="">
<input type="hidden" name="vault_wrap" value="">
<div class="fields">
<label for="current-password">{{ __('account.password.current') }}</label>
<div class="ctl">
<input type="password" id="current-password" required maxlength="1024" autocomplete="current-password" data-account-password="current" @if ($errors->has('current_password')) aria-invalid="true" aria-describedby="current-error" @endif>
<x-field-error id="current-error" :messages="$errors->get('current_password')" />
</div>
<label for="password">{{ __('account.password.new') }}</label>
<div class="ctl">
<input type="password" id="password" required minlength="10" maxlength="1024" autocomplete="new-password" data-account-password="new" aria-describedby="password-hint @if ($errors->has('password')) password-error @endif" @if ($errors->has('password')) aria-invalid="true" @endif>
<x-field-error id="password-error" :messages="$errors->get('password')" />
<span class="hint" id="password-hint">{{ __('account.register.password_hint') }}</span>
</div>
<label for="password_confirmation">{{ __('account.password.confirmation') }}</label>
<div class="ctl">
<input type="password" id="password_confirmation" required maxlength="1024" autocomplete="new-password" data-account-password="repeat" @if ($errors->has('password_confirmation')) aria-invalid="true" aria-describedby="confirmation-error" @endif>
<x-field-error id="confirmation-error" :messages="$errors->get('password_confirmation')" />
</div>
<div class="after"><p class="hint">{{ __('account.password.keys') }}</p></div>
@include('account.partials.account-keys', ['submit' => __('account.password.submit')])
</div>
</form>
</div>
@endsection
