@extends('layouts.site')

@section('title', __('account.collections.new_title'))

@section('modules', 'account')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'collections'])
@include('account.partials.pastes-tabs', ['current' => 'collections'])
<h3>{{ __('account.collections.new_title') }}</h3>
@foreach (['collection', 'form_token'] as $key)
@if ($errors->has($key))
<x-notice type="error">{{ $errors->first($key) }}</x-notice>
@endif
@endforeach
@include('account.partials.collection-fields', ['action' => route('account.collections.store'), 'submit' => __('account.collections.create'), 'token' => $formToken ?? null])
<p class="hint">{{ __('account.collections.rules') }}</p>
</div>
@endsection
