@use('App\View\Format')
@extends('layouts.site')
@php
    $collectOpen = array_values(array_filter($collections, static fn ($collection): bool => $collection->contains !== true && $collection->items < 500));
@endphp

@section('title', __('public.collect.title'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="collect-list">
<h2>{{ __('public.collect.title') }}</h2>
<p class="target"><a href="{{ route('paste.show', ['id' => $paste->id]) }}"><bdi>{{ Format::title($paste) }}</bdi></a></p>
@if ($collections !== [])
<form method="post" action="{{ route('paste.collect.store', ['id' => $paste->id]) }}" class="form">
@csrf
<fieldset class="radios">
<legend>{{ __('public.collect.existing') }}</legend>
@foreach ($collections as $collection)
@php($collectFull = $collection->contains === true || $collection->items >= 500)
<label class="check"><input type="radio" name="collection_id" value="{{ $collection->id }}" required @disabled($collectFull) @checked(! $collectFull && $collectOpen !== [] && $collectOpen[0]->id === $collection->id)><bdi dir="auto">{{ Format::cleanTitle($collection->title) }}</bdi> <span class="meta">· {{ trans_choice('public.collections.items_count', $collection->items, ['count' => Format::number($collection->items)]) }}@if ($collection->contains === true) · {{ __('public.collect.already') }}@elseif ($collection->items >= 500) · {{ __('public.collect.full') }}@endif</span></label>
@endforeach
</fieldset>
@if ($collectOpen !== [])
<div class="field">
<label for="note">{{ __('public.collect.fields.note') }}</label>
<input type="text" id="note" name="note" maxlength="200" autocomplete="off" dir="auto">
</div>
<div class="submit"><x-button :primary="true">{{ __('public.collect.add') }}</x-button></div>
@endif
</form>
@if ($more)
<p class="hint"><a href="{{ route('account.collections') }}">[&nbsp;{{ __('public.collect.more') }}&nbsp;]</a></p>
@endif
@else
<x-empty :text="__('public.collect.none')" />
@endif
@if (! $atLimit)
<details class="more disclose" @if ($collections === []) open @endif>
<summary>[&nbsp;{{ __('public.collect.new') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<form method="post" action="{{ route('paste.collect.store', ['id' => $paste->id]) }}" class="form">
@csrf
<x-form-token :token="$formToken ?? null" />
<div class="field">
<label for="title">{{ __('public.collect.fields.title') }}</label>
<input type="text" id="title" name="title" required maxlength="120" autocomplete="off" dir="auto">
</div>
<div class="field">
<label for="visibility">{{ __('public.collect.fields.visibility') }}</label>
<span class="select"><select id="visibility" name="visibility" aria-describedby="visibility-hint">
@foreach ($visibilities as $visibility)
<option value="{{ $visibility }}" @selected($visibility === 'private')>{{ __('public.who.'.$visibility) }}</option>
@endforeach
</select></span>
<span class="hint" id="visibility-hint">{{ __('public.collections.visibility_hint') }}</span>
</div>
<div class="field">
<label for="new-note">{{ __('public.collect.fields.note') }}</label>
<input type="text" id="new-note" name="note" maxlength="200" autocomplete="off" dir="auto">
</div>
<div class="submit"><x-button :primary="$collections === []">{{ __('public.collect.create') }}</x-button></div>
</form>
</div>
</details>
@else
<p class="hint">{{ __('public.collect.limit') }}</p>
@endif
<p><a href="{{ route('paste.show', ['id' => $paste->id]) }}">[&nbsp;{{ __('public.collect.back') }}&nbsp;]</a></p>
</div>
@endsection
