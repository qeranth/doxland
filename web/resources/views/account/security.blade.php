@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')

@section('title', __('account.security.title'))

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'security'])
<h3>{{ __('account.security.title') }}</h3>
<p class="hint">{{ __('account.security.intro') }}</p>
<ul class="acct-rows">
<li class="acct-line"><span>@if ($security['passwordChangedAt'] !== null){{ Format::rich('account.security.password', ['when' => When::html($security['passwordChangedAt'])]) }}@else{{ __('account.security.password_plain') }}@endif</span> <a href="{{ route('account.password') }}">[&nbsp;{{ __('account.security.change') }}&nbsp;]</a></li>
<li class="acct-line"><span>{{ __('account.overview.security_2fa.'.$security['twoFactor']->value) }}</span> <a href="{{ route('account.2fa') }}">[&nbsp;{{ __('account.overview.security_2fa_action.'.$security['twoFactor']->value) }}&nbsp;]</a></li>
@if ($security['passkeys'] !== null)
<li class="acct-line"><span>{{ __('account.security.passkeys', ['count' => Format::number($security['passkeys'])]) }}</span> <a href="{{ route('account.passkeys') }}">[&nbsp;{{ __('account.security.manage') }}&nbsp;]</a></li>
@endif
<li class="acct-line"><span>{{ __('account.security.devices', ['count' => Format::number($security['devices'])]) }}</span> <a href="{{ route('account.sessions') }}">[&nbsp;{{ __('account.security.review') }}&nbsp;]</a></li>
</ul>
</div>
@endsection
