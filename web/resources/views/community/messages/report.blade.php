@use('App\View\NameRef')
@extends('layouts.site')
@php
    $dmWith = NameRef::from($with ?? null);
    $dmReasons = ['harassment', 'spam', 'illegal', 'other'];
@endphp

@section('title', __('community.messages.report_title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'messages')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
<div class="confirm dm-page">
<h2>{{ __('community.messages.report_title') }}</h2>
@if ($dmWith !== null)
<p class="target"><x-name :user="$dmWith" context="dm" /></p>
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
<form method="post" action="{{ url('/messages/'.$dmWith->username.'/report') }}" class="form narrow" data-dm-report data-me="{{ is_string($me ?? null) ? $me : '' }}" data-with="{{ is_string($withId ?? null) ? $withId : '' }}" data-with-name="{{ $dmWith->username }}" data-conv="{{ is_string(data_get($conv ?? null, 'id')) ? data_get($conv, 'id') : '' }}">
@csrf
<input type="hidden" name="items" value="" data-dm-report-items>
<fieldset class="dm-report-pick" @if ($errors->has('items')) aria-describedby="items-error" @endif>
<legend>{{ __('community.messages.report_choose') }}</legend>
<ol class="dm-thread dm-report-list" data-dm-report-list data-user-content></ol>
<x-field-error id="items-error" :messages="$errors->get('items')" />
</fieldset>
<fieldset class="radios" @if ($errors->has('reason')) aria-describedby="reason-error" @endif>
<legend>{{ __('public.report.reason') }}</legend>
@foreach ($dmReasons as $dmReason)
<label class="check"><input type="radio" name="reason" value="{{ $dmReason }}" required @if ($loop->first) id="reason" @endif>{{ __('community.messages.report_reasons.'.$dmReason) }}</label>
@endforeach
<x-field-error id="reason-error" :messages="$errors->get('reason')" />
</fieldset>
<div class="field">
<label for="dm-note">{{ __('community.messages.report_note') }}</label>
<textarea id="dm-note" name="note" rows="4" maxlength="500" data-remaining></textarea>
</div>
<p class="hint">{{ __('community.messages.report_proof') }} <a class="nowrap" href="{{ url('/rules') }}">[&nbsp;{{ __('public.report.rules_link') }}&nbsp;]</a></p>
<div class="submit"><x-button :primary="true">{{ __('community.messages.report_send') }}</x-button><span class="status" data-form-status aria-live="polite"></span></div>
</form>
@else
<x-empty :text="__('community.messages.cannot')" />
@endif
</div>
@endsection
