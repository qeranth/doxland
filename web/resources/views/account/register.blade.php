@use('Illuminate\Support\Facades\Vite')
@extends('layouts.site')

@section('title', __('account.register.title'))

@section('modules', 'account')

@section('content')
<div class="panel panel-narrow acct-auth">
<h2>{{ __('account.register.title') }}</h2>
<p>{{ __('account.register.why') }}</p>
@foreach (['register', 'pow'] as $key)
@if ($errors->has($key))
<x-notice type="error">{{ $errors->first($key) }}</x-notice>
@endif
@endforeach
<form method="post" action="{{ route('register.store') }}" class="pform" data-account-keys="register" data-nav="reload" data-pow-scope="register" data-pow-worker="{{ Vite::asset('resources/ts/workers/pow.worker.ts') }}" data-pow-challenge="{{ $challenge?->challenge ?? '' }}">
@csrf
<input type="hidden" name="password_proof" value="">
<input type="hidden" name="vault_wrap" value="">
@if (is_string($userId ?? null))
<input type="hidden" name="user_id" value="{{ $userId }}">
@endif
<div class="fields">
<label for="username">{{ __('account.register.username') }}</label>
<div class="ctl">
<input type="text" id="username" name="username" required minlength="3" maxlength="24" pattern="[A-Za-z0-9_]{3,24}" value="{{ old('username') }}" autocomplete="username" autocapitalize="off" spellcheck="false" dir="ltr" aria-describedby="username-hint @if ($errors->has('username')) username-error @endif" @if ($errors->has('username')) aria-invalid="true" @endif>
<x-field-error id="username-error" :messages="$errors->get('username')" />
<span class="hint" id="username-hint">{{ __('account.register.username_hint') }}</span>
</div>
<label for="password">{{ __('account.register.password') }}</label>
<div class="ctl">
<input type="password" id="password" required minlength="10" maxlength="1024" autocomplete="new-password" data-account-password="new" aria-describedby="password-hint @if ($errors->has('password')) password-error @endif" @if ($errors->has('password')) aria-invalid="true" @endif>
<x-field-error id="password-error" :messages="$errors->get('password')" />
<span class="hint" id="password-hint">{{ __('account.register.password_hint') }}</span>
</div>
<label for="password_confirmation">{{ __('account.register.confirmation') }}</label>
<div class="ctl">
<input type="password" id="password_confirmation" required maxlength="1024" autocomplete="new-password" data-account-password="repeat" @if ($errors->has('password_confirmation')) aria-invalid="true" aria-describedby="confirmation-error" @endif>
<x-field-error id="confirmation-error" :messages="$errors->get('password_confirmation')" />
</div>
<div class="after">
<x-notice type="info" id="no-reset">{{ __('account.register.no_reset') }}</x-notice>
<label class="check"><input type="checkbox" name="no_reset" value="1" required aria-describedby="no-reset @if ($errors->has('no_reset')) understand-error @endif" @if ($errors->has('no_reset')) aria-invalid="true" @endif>{{ __('account.register.understand') }}</label>
<x-field-error id="understand-error" :messages="$errors->get('no_reset')" />
</div>
<div class="after acts">
<x-button primary data-account-submit hidden>{{ __('account.register.submit') }}</x-button>
<x-pow :challenge="$challenge" />
<span class="status" data-account-status role="status" aria-live="polite"></span>
</div>
<noscript><div class="after"><p class="notice notice-info">[*] {{ __('account.auth.nojs') }}</p></div></noscript>
</div>
</form>
<p class="aside">{{ __('account.register.have_account') }} <a href="{{ route('login') }}">[&nbsp;{{ __('account.register.login') }}&nbsp;]</a></p>
</div>
@endsection
