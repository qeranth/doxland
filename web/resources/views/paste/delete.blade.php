@use('App\View\Format')
@extends('layouts.site')

@section('title', __('public.delete.title'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="confirm">
<h2>{{ __('public.delete.title') }}</h2>
<p class="target"><a href="{{ route('paste.show', ['id' => $paste->id]) }}" data-keep-fragment><bdi>{{ $paste->encrypted ? __('public.e2e.untitled_wait') : Format::title($paste) }}</bdi></a></p>
<form method="post" action="{{ route('paste.destroy', ['id' => $paste->id]) }}" class="form" data-keep-fragment>
@csrf
<p>{{ __('public.delete.owner_text') }}</p>
@if ($byToken)
<div class="field">
<label for="delete_token">{{ __('public.delete.token') }}</label>
<input type="text" id="delete_token" name="delete_token" required maxlength="47" autocomplete="off" spellcheck="false" autocapitalize="off" dir="ltr" aria-describedby="delete-hint @if ($errors->has('delete_token')) delete-error @endif" @if ($errors->has('delete_token')) aria-invalid="true" @endif>
<span class="hint" id="delete-hint">{{ __('public.delete.token_text') }}</span>
<x-field-error id="delete-error" :messages="$errors->get('delete_token')" />
</div>
@endif
<div class="submit"><x-button :primary="true" :danger="true">{{ __('public.delete.submit') }}</x-button> <a href="{{ route('paste.show', ['id' => $paste->id]) }}" data-keep-fragment>[&nbsp;{{ __('public.delete.cancel') }}&nbsp;]</a></div>
</form>
</div>
@endsection
