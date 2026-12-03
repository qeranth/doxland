@use('App\View\Format')
@extends('layouts.site')
@php
    $decision = ($against ?? null) === 'removed' ? 'removed' : 'hidden';
@endphp

@section('title', __('public.appeal.title'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="confirm">
<h2>{{ __('public.appeal.title') }}</h2>
<p class="target">@if ($decision === 'hidden')<a href="{{ route('paste.show', ['id' => $pasteId]) }}"><code>{{ $pasteId }}</code></a>@else<code>{{ $pasteId }}</code>@endif</p>
<x-notice type="info">{{ $decision === 'removed' ? __('public.appeal.against_removed') : __('public.appeal.against_hidden') }}</x-notice>
@if (($appeal ?? null) !== null)
@include('paste.partials.appeal-state', ['appeal' => $appeal, 'offer' => false])
@endif
@if ($appealable)
<form method="post" action="{{ route('paste.appeal.store', ['id' => $pasteId]) }}" class="form">
@csrf
<x-form-token :token="$formToken ?? null" />
<div class="field">
<label for="reason">{{ __('public.appeal.fields.reason') }}</label>
<textarea id="reason" name="reason" rows="8" minlength="{{ $minReason }}" maxlength="{{ $maxReason }}" required data-remaining dir="auto" aria-describedby="reason-hint @if ($errors->has('reason')) reason-error @endif" @if ($errors->has('reason')) aria-invalid="true" @endif>
{{ $draft }}</textarea>
<span class="hint" id="reason-hint">{{ __('public.appeal.text') }} {{ __('public.appeal.reason_hint', ['min' => Format::number($minReason), 'max' => Format::number($maxReason)]) }}</span>
<x-field-error id="reason-error" :messages="$errors->get('reason')" />
</div>
<p class="hint">{{ __('public.appeal.once') }} {{ __('public.appeal.private') }}</p>
<div class="submit"><x-button :primary="true">{{ __('public.appeal.submit') }}</x-button></div>
</form>
@else
<x-empty :text="__('public.appeal.closed')" />
@endif
<p class="more"><a href="{{ route('account.appeals') }}">[&nbsp;{{ __('public.appeal.all') }}&nbsp;]</a> <a href="{{ route('account.pastes') }}">[&nbsp;{{ __('public.appeal.my_pastes') }}&nbsp;]</a></p>
</div>
@endsection
