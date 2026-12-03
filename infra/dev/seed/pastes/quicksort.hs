module Main where

quicksort :: Ord a => [a] -> [a]
quicksort [] = []
quicksort (p:xs) = quicksort smaller ++ [p] ++ quicksort larger
  where
    smaller = [x | x <- xs, x < p]
    larger  = [x | x <- xs, x >= p]

main :: IO ()
main = print (quicksort [3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5])
