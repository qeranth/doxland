@extends('layouts.site')
@php
    $dmCannot = is_string($error ?? null) || $errors->has('username');
@endphp

@section('title', __('community.messages.new'))
@section('robots', 'noindex, nofollow')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
<div class="panel cm-page dm-page">
<p class="dm-back"><a href="{{ url('/messages') }}">{{ __('community.messages.back') }}</a></p>
<h2>{{ __('community.messages.new') }}</h2>
@if ($dmCannot)
<x-notice type="error">{{ __('community.messages.cannot') }}</x-notice>
@endif
<form method="post" action="{{ url('/messages/new') }}" class="form narrow">
@csrf
<div class="field">
<label for="dm-username">{{ __('community.messages.username') }}</label>
<input type="text" id="dm-username" name="username" required minlength="3" maxlength="24" pattern="[a-z0-9_]{3,24}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" value="{{ is_string($username ?? null) ? $username : '' }}" @if ($dmCannot) aria-invalid="true" @endif>
</div>
<div class="submit"><x-button :primary="true">{{ __('community.messages.continue') }}</x-button></div>
</form>
</div>
@endsection
