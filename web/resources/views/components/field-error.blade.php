@props(['messages' => []])
@foreach ($messages as $message)
<span {{ $attributes->class(['field-error']) }}>[!] {{ $message }}</span>
@endforeach
