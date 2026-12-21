# Real-phone checklist (gate G2)

This is the last test before launch. It takes about 30 minutes. You need two hands: one for the phone you test, one for a second phone (or a pen and paper) to write down results.

The app is at <https://evanmcdowell31.github.io/price-match-scanner/>.

The app helps you ask for a price match. It never promises one. The store decides at the register. Its three verdicts are "Will match", "Check first" and "Won't match".

## 1. Before you start

**Phones.** Use as many of these as you have. Do the whole list on the first phone, then only parts 2, 3 and 4 on the others.

1. An iPhone Pro on iOS 27.3.
2. An iPhone on iOS 26.x.
3. The iPhone Duo, using its outer display, if you have one.
4. An Android phone with Google Play services, in Chrome.

**20 products.** Gather 20 items with barcodes, at home or in a store. Among them:

- a small can or tube with a short UPC-E code (the short barcode, 6 to 8 digits);
- glossy or curved packaging (a foil bag, a shiny bottle);
- one scanned in a dim aisle or a dim room;
- one shelf label (the price tag on the shelf, not the package).

Mix in some plain boxes and cans too. Include a book if you can: it should not be looked up.

**Also have:**

- a stopwatch, or the phone's clock with seconds;
- a second phone with a camera, for the QR code in part 6;
- the phone's auto-lock set to 30 seconds (Settings, then Display), for part 6. Set it back afterwards;
- a few real prices you saw for one of the 20 items at another store, for part 5.

## 2. Install

1. Open the page above in Safari (iPhone) or Chrome (Android).
2. iPhone: tap the Share button, then "Add to Home Screen", then "Add".
3. Android: tap Chrome's install prompt, or the menu (three dots), then "Install app" or "Add to Home screen".
4. Close the browser.
5. Open the app from its new icon on the home screen.

You should see: the header "Price Match Scanner", the title "Scan", and a bar at the bottom with "Scan", "Purchases" and "Settings".

Tick when done: iPhone Pro [ ] iPhone 26.x [ ] iPhone Duo [ ] Android [ ]

## 3. Gate G2: scanning

For each of the 20 products:

1. Open "Scan".
2. Hold the product ready, with the barcode in view.
3. Start the stopwatch and tap "Start camera" at the same time.
4. Hold the barcode inside the box.
5. Stop the stopwatch the moment the app moves to the "Product" screen. That is the code being accepted.
6. Write down the seconds.
7. Compare the number on the Product screen (it starts with "UPC" or "Barcode") with the number printed under the bars. Write "yes" if they match.
8. For a short UPC-E code, the screen shows the longer 12-digit form. The first and last digits are the same as on the short code. Check those two digits.
9. Tap "Scan" at the bottom to go back and start the next one.

Fill in one row for each product. Write the phone in the "Phone" column (for example "iPhone Pro").

| # | Product | Phone | Seconds | Right code (yes or no) | Notes |
|---|---------|-------|---------|------------------------|-------|
| 1 |  |  |  |  |  |
| 2 |  |  |  |  |  |
| 3 |  |  |  |  |  |
| 4 |  |  |  |  |  |
| 5 |  |  |  |  |  |
| 6 |  |  |  |  |  |
| 7 |  |  |  |  |  |
| 8 |  |  |  |  |  |
| 9 |  |  |  |  |  |
| 10 |  |  |  |  |  |
| 11 |  |  |  |  |  |
| 12 |  |  |  |  |  |
| 13 |  |  |  |  |  |
| 14 |  |  |  |  |  |
| 15 |  |  |  |  |  |
| 16 |  |  |  |  |  |
| 17 |  |  |  |  |  |
| 18 |  |  |  |  |  |
| 19 |  |  |  |  |  |
| 20 |  |  |  |  |  |

**If a scan is slow or misses:**

1. Wait. After 4 seconds the app says "Move the phone back a little and let the barcode fill the box." Do what it says. This is the fix for small codes.
2. Tap "Torch" if you see it (not every phone has one), or "Zoom" and slide it.
3. After 10 seconds the app puts your cursor in the typed field. Type the number under the barcode and tap "Look up". Note "typed" in the Notes column.
4. Write down the full seconds it took, even when you gave up and typed.

**You pass when all three are true:**

- Half of the scans, or more, were accepted within 2 seconds.
- Nine in ten (18 of 20) were accepted within 5 seconds.
- No wrong code was accepted, ever. One "no" in the "Right code" column is a fail, even if everything else is fast.

If a wrong code was accepted, stop and write down the product, the phone, the code printed and the code shown. This matters more than anything else in the test.

## 4. Typed entry, camera refused

1. In the browser's settings for this site, set the camera to "Block" (iPhone: Settings, then Safari, then Camera, then "Deny". Android Chrome: the lock icon by the address, then Permissions, then Camera, then Block).
2. Open the app and tap "Scan".
3. Tap "Start camera".
4. You should see a message that starts "The camera is blocked for this site." and ends "Or type the number under the barcode below."
5. Tap the field "Or type the number under the barcode".
6. Type the number under the barcode of one product. Digits only.
7. Tap "Look up".
8. You should land on the "Product" screen with the same number.
9. Type a short 8-digit number. You should be asked "Small-package UPC-E or EAN-8?" with two buttons, "UPC-E" and "EAN-8". Pick the one that fits.
10. Type a number with one wrong digit. You should see "That number doesn't add up" or "That isn't a valid ... number", and no product screen.
11. Put the camera setting back to "Ask" or "Allow".

## 5. The product screen

Scan or type the code of an item you know a price for.

1. Tap "I'm at" in the header (it may say "Pick your store" first). The box "Which store are you in?" opens. Pick a store, such as one you really shop at.
2. Look at the top of the Product screen, under the title "Product". The first line is the lead line: what to ask for. Under it you should see the name, the brand, and a line that starts "Model number" (or a note that it is not known).
3. Wait for "Looking for prices…" to finish. The lead line should read one of: "Ask for $X at <store>", "Check first: <store> may match <competitor>'s price; the store decides at the register. Open its card to see what to confirm.", or a line saying no offer here looks like one the store may match. If you did not pick a store it asks you to pick one.
4. Look at the chip next to the lead line. It should say "Will match" or "Check first" (or "Won't match" lower down). It is a word plus an icon, not a colour alone.
5. Scroll to "Check live prices". Tap one button, such as "Check Target". It opens that store's own site in the browser, in a new tab. You should see that store's search for this item (it may find nothing, which is fine). Go back to the app.
6. Scroll to "Add a price you found". In "Competitor: type to narrow the list", type a store name and choose it from "Competitor".
7. In "Price", type a price you saw, such as 24.99.
8. Tap "Add this price".
9. You should see "Added $24.99 at <store>. Its verdict is in the list above." The price shows under "Prices found" with a chip.
10. Add a second price the same way, at another store, such as 99.99.
11. Under "Prices found", find that second price. Only prices you added have a "Remove" button. Tap "Remove" under it.
12. You should see "Remove this price? Its card goes with it.", with "Yes, remove it" and "Keep it".
13. Tap "Keep it". The price should stay.
14. Tap "Remove" again.
15. Tap "Yes, remove it". That price should be gone from "Prices found". The first price you added should stay.
16. Tap "Edit" near the top. Change "Model number" to a made-up one, such as TEST-123, and tap "Save changes".
17. The form should close, and the model number line now ends "(your edit)". A screen reader says "Saved your changes to this product."
18. Tap "Scan" at the bottom.
19. Scan a book's barcode, the one that starts 978 or 979. If you have no book, skip to step 21.
20. The Product screen should open and say "Book, not looked up: this is a book or magazine number (ISBN or ISSN). Check the stores' own sites instead." It should show "Check live prices" buttons and "Add a price you found", but no lead line and no "Edit".
21. Scan or type the code of your first item again, to open its Product screen for part 6.

## 6. The cashier card

1. On the Product screen, tap "Open card" next to a lead or offer that has a chip.
2. You should see the title "Cashier card".
3. Check "Model number" is shown in large letters. If it says "Model number not known", go back and add one with "Edit".
4. If you see "What to show the cashier", check the list reads sensibly.
5. Leave the phone alone for longer than its auto-lock time (see part 1). The screen should stay on. Write "locked" in the notes if it turned off.
6. Scroll to "QR code". Point the camera of the second phone at it. It should offer to open a web address, the same one printed under the picture. You do not need to open it.
7. Read the card. Write in your notes if anything on it promises a match or calls a price "the lowest" or "the best". The store decides at the register.

## 7. "I bought it" and the windows

1. On the card, tap "I bought it".
2. In "Price paid", type a price.
3. Leave "Day you bought it" as today, or pick a day.
4. Pick "In store" or "Online" under "Where you bought it".
5. Tap "Save purchase".
6. The app should move to Purchases, and the purchase line should start "Paid $X on <day>". A screen reader says "Purchase saved." If you typed more than 2 decimals, such as 24.999, the price shows rounded ($25.00), and a screen reader also says "More than 2 decimals: rounded to $25.00."
7. If you are not on Purchases, tap "Purchases" at the bottom.
8. You should see the purchase with its price-adjustment windows: each has a last day and a count such as "26 days left", or "Check the store's policy" when the policy gives no days.
9. Tap "Add to calendar". The phone should download a calendar file, or offer to add it to your calendar. A screen reader says "Calendar file downloaded."
10. Open the downloaded .ics file (iPhone: Files app, Downloads; Android: the Downloads notification). Add the reminder to the phone's calendar.
11. Open the Calendar app. The reminder should be on the last day, with the store's name.
12. Back in the app, delete the test purchase: tap "Delete", then "Yes, delete it".

## 8. Settings

1. Tap "Settings" at the bottom.
2. Under "Where you shop", check "You're at <store>." matches the store you picked. Tap "Change store" and pick another. Check the header changed to "I'm at <that store>".
3. Under "Member tiers", pick a tier for a store that has one. Reload the page. The tier should still be set.
4. Scroll to "Your data". Leave "Include keys" unticked. Tap "Export a backup". You should see "Saved <file name>, without your keys." and a file is saved to the phone. A screen reader says "Backup saved."
5. Change the store again, to prove the import does something.
6. Under "Restore", tap "Backup file" and choose the file you just saved.
7. Tap "Import the backup". You should see "Imported ..." or "Nothing in the file was new."
8. Only if you have a key: under "Your keys", type or paste it into its field, such as "SearchApi key", and tap "Save". You should see "Saved: " followed by only the last 4 characters of the key, and the rest hidden. Then tap "Forget all keys" and "Yes, forget all keys" if you do not want to keep it.

## 9. Offline

1. Look up one product while online, so the app has saved it. Note its code.
2. Turn on airplane mode. Leave Wi-Fi off too.
3. Close the app fully, then open it from the home-screen icon.
4. You should see a banner: "Offline — showing saved data".
5. Scan, or type, the code you looked up in step 1.
6. The Product screen should open with the saved data, and the banner should end with a date: "Offline — showing saved data from <date>". The product shows "Saved copy from <date>".
7. Tap "Open card". It should still open.
8. Tap "Scan" at the bottom. Scan, or type, the code of a product you have not looked up on this phone.
9. The lead line at the top of the Product screen should read "You're offline, and this item hasn't been looked up on this device: its lookup needs the network."
10. Leave that screen open and turn airplane mode off. The banner should go away. Without a tap from you, the screen should look the item up: its name shows (or "No source knows this item yet"), and the lead line changes to one of the lines in part 5, step 3.
11. If a banner says "Update ready", tap "Reload".

## 10. Every "Check live" link, once

The "Check <store>" buttons on the Product screen open a store's own search for the item. Some stores show only for certain stores you pick under "I'm at", so pick different stores to see them all. Over the test, tap each one once and tick it if it opens a sensible search page for that store (even if it finds nothing).

Next to each, write "wrong page" (it opens the wrong place), "broken" (an error or blank page), or "no button" (never saw it).

- [ ] Target
- [ ] Walmart
- [ ] Best Buy
- [ ] Amazon
- [ ] Costco
- [ ] Sam's Club
- [ ] BJ's Wholesale Club
- [ ] Kohl's
- [ ] Macy's
- [ ] Nordstrom
- [ ] JCPenney
- [ ] Staples
- [ ] Office Depot/OfficeMax
- [ ] Micro Center
- [ ] Newegg
- [ ] B&H Photo
- [ ] Apple Store
- [ ] GameStop
- [ ] IKEA
- [ ] Wayfair
- [ ] The Home Depot
- [ ] Lowe's
- [ ] Menards
- [ ] Ace Hardware
- [ ] Harbor Freight
- [ ] Tractor Supply
- [ ] Dick's Sporting Goods
- [ ] Bass Pro Shops / Cabela's
- [ ] REI
- [ ] PetSmart
- [ ] Petco
- [ ] Chewy
- [ ] Kroger
- [ ] Fred Meyer (Kroger)
- [ ] H-E-B
- [ ] Albertsons / Safeway
- [ ] Meijer
- [ ] Aldi
- [ ] Walgreens
- [ ] CVS
- [ ] Michaels
- [ ] AutoZone
- [ ] O'Reilly Auto Parts
- [ ] Advance Auto Parts
- [ ] adidas
- [ ] Barnes & Noble
- [ ] Brownells
- [ ] Champs
- [ ] Foot Locker
- [ ] Grainger
- [ ] L.L. Bean
- [ ] Midway USA
- [ ] Nike
- [ ] Patagonia
- [ ] Quill
- [ ] Zappos
- [ ] eBay

The app does not load these pages itself. They open in the browser.

## 11. What to send back

Send all of these:

1. The filled-in scan table from part 3, one per phone.
2. Whether you passed or failed the three rules in part 3, in one line each.
3. Your notes from parts 4 to 9: anything that did not match what this page says you should see.
4. The ticked list from part 10, with every "wrong page", "broken" or "no button".
5. For each phone: its model, and the iOS or Android version (iPhone: Settings, then General, then About; Android: Settings, then About phone), and the browser.
6. Photos or screenshots of anything that looked wrong.
