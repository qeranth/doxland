@extends('layouts.site')

@section('title', __('account.collections.title'))

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'collections'])
@include('account.partials.pastes-tabs', ['current' => 'collections'])
<p class="hint">{{ __('account.collections.text') }}</p>
<p class="actions"><a href="{{ route('account.collections.new') }}">[&nbsp;{{ __('account.collections.new') }}&nbsp;]</a></p>
@include('collection.partials.list', ['collections' => $collections, 'owned' => true, 'empty' => __('account.collections.none')])
<x-pager :next="$next" :first="$first ? null : route('account.collections')" />
<p class="hint">{{ __('account.collections.rules') }}</p>
</div>
@endsection
