@use('App\View\Format')
@extends('layouts.site')

@section('title', __('account.collections.manage_title', ['title' => Format::cleanTitle($collection->title)]))

@section('modules', 'account')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'collections'])
@include('account.partials.pastes-tabs', ['current' => 'collections'])
<h3><bdi>{{ Format::cleanTitle($collection->title) }}</bdi></h3>
@if ($collection->status === 'hidden')
<x-notice type="info">{{ __('public.collections.hidden') }}</x-notice>
@endif
<p class="actions"><a href="{{ route('collection.show', ['id' => $collection->id]) }}">[&nbsp;{{ __('account.collections.view') }}&nbsp;]</a> <a href="{{ route('account.collections') }}">[&nbsp;{{ __('account.collections.back') }}&nbsp;]</a> <span class="meta">{{ trans_choice('public.collections.items_count', $collection->items, ['count' => Format::number($collection->items)]) }} · {{ __('public.visibility.'.$collection->visibility) }}</span></p>
@if ($errors->has('collection'))
<x-notice type="error">{{ $errors->first('collection') }}</x-notice>
@endif
<h3>{{ __('account.collections.items') }}</h3>
@include('collection.partials.items', ['items' => $items, 'manage' => true, 'page' => $page->page, 'pages' => $page->pages])
@include('collection.partials.pager', ['previous' => $previous, 'next' => $next])
<h3>{{ __('account.collections.add_title') }}</h3>
@if ($errors->has('item'))
<x-notice type="error" id="item-error">{{ $errors->first('item') }}</x-notice>
@endif
<form method="post" action="{{ route('account.collections.items', ['id' => $collection->id]) }}" class="pform">
@csrf
<div class="fields">
<label for="paste">{{ __('account.collections.fields.paste') }}</label>
<div class="ctl">
<input type="text" id="paste" name="paste" required maxlength="2048" autocomplete="off" spellcheck="false" autocapitalize="off" dir="ltr" aria-describedby="paste-hint @if ($errors->has('item')) item-error @endif" @if ($errors->has('item')) aria-invalid="true" @endif>
<span class="hint" id="paste-hint">{{ __('account.collections.paste_hint') }}</span>
</div>
<label for="note">{{ __('account.collections.fields.note') }}</label>
<div class="ctl">
<input type="text" id="note" name="note" maxlength="200" autocomplete="off" dir="auto" aria-describedby="note-hint">
<span class="hint" id="note-hint">{{ __('account.collections.note_hint') }}</span>
</div>
<div class="after acts"><x-button>{{ __('account.collections.add') }}</x-button></div>
</div>
</form>
<h3>{{ __('account.collections.settings') }}</h3>
@include('account.partials.collection-fields', ['action' => route('account.collections.update', ['id' => $collection->id]), 'submit' => __('account.collections.save'), 'token' => null])
<fieldset class="zone zone-danger">
<legend><h3>{{ __('account.collections.delete_title') }}</h3></legend>
<p class="hint">{{ __('account.collections.delete_hint') }}</p>
<form method="post" action="{{ route('account.collections.destroy', ['id' => $collection->id]) }}" class="pform">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<div class="fields">
<div class="after"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('account.collections.delete_confirm_box') }}</label></div>
<div class="after acts"><x-button danger data-confirm="{{ __('account.collections.delete_confirm', ['title' => Format::cleanTitle($collection->title)]) }}">{{ __('account.collections.delete') }}</x-button></div>
</div>
</form>
<p class="hint">{{ __('account.collections.reauth_hint') }}</p>
</fieldset>
</div>
@endsection
