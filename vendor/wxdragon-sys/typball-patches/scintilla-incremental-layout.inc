		// Typball patch: incremental layout (inserted by vendor/wxdragon-sys/build.rs, which says why).
		// The text of this line changed, or may have (validity is checkTextAndStyle: the positions in
		// `ll` are right for the characters and styles that `ll` holds). For a long line, find what is
		// the same at the start and at the end, measure only the part in between, and move the
		// positions of the end along.
		bool layoutReused = false;
		if ((lineLength >= 16384) && (ll->numCharsInLine >= 16384) && (lineLength <= ll->maxLineLength) &&
			surface && !vstyle.someStylesForceCase && (vstyle.edgeState != EDGE_BACKGROUND) &&
			(model.pdoc->dbcsCodePage == SC_CP_UTF8)) {
			const int oldLength = ll->numCharsInLine;
			const int newLength = static_cast<int>(lineLength);
			const int common = std::min(oldLength, newLength);
			constexpr int chunk = 4096;
			char chunkChars[chunk];
			unsigned char chunkStyles[chunk];
			// How much is the same at the start (characters and styles)
			int prefix = 0;
			while (prefix < common) {
				const int n = std::min(common - prefix, chunk);
				model.pdoc->GetCharRange(chunkChars, posLineStart + prefix, n);
				model.pdoc->GetStyleRange(chunkStyles, posLineStart + prefix, n);
				int same = 0;
				if ((memcmp(chunkChars, &ll->chars[prefix], n) == 0) &&
					(memcmp(chunkStyles, &ll->styles[prefix], n) == 0)) {
					same = n;
				} else {
					while ((chunkChars[same] == ll->chars[prefix + same]) &&
						(chunkStyles[same] == ll->styles[prefix + same]))
						same++;
				}
				prefix += same;
				if (same < n)
					break;
			}
			// How much is the same at the end
			int suffix = 0;
			const int suffixMax = common - prefix;
			while (suffix < suffixMax) {
				const int n = std::min(suffixMax - suffix, chunk);
				const int fromNew = newLength - suffix - n;
				const int fromOld = oldLength - suffix - n;
				model.pdoc->GetCharRange(chunkChars, posLineStart + fromNew, n);
				model.pdoc->GetStyleRange(chunkStyles, posLineStart + fromNew, n);
				int same = 0;
				if ((memcmp(chunkChars, &ll->chars[fromOld], n) == 0) &&
					(memcmp(chunkStyles, &ll->styles[fromOld], n) == 0)) {
					same = n;
				} else {
					while ((chunkChars[n - 1 - same] == ll->chars[fromOld + n - 1 - same]) &&
						(chunkStyles[n - 1 - same] == ll->styles[fromOld + n - 1 - same]))
						same++;
				}
				suffix += same;
				if (same < n)
					break;
			}
			const int changedOld = oldLength - prefix - suffix;
			const int changedNew = newLength - prefix - suffix;
			if ((changedOld == 0) && (changedNew == 0)) {
				// Nothing changed
				ll->styles[newLength] = (posLineEnd > posLineStart) ? model.pdoc->StyleIndexAt(posLineEnd - 1) : 0;
				ll->validity = (ll->widthLine != width) ? LineLayout::ValidLevel::positions : LineLayout::ValidLevel::lines;
				layoutReused = true;
			} else if (changedNew < (newLength / 2)) {
				const auto isTrail = [](char ch) noexcept {
					return (static_cast<unsigned char>(ch) & 0xC0) == 0x80;
				};
				// Measure again from a little before the change: from a character start and, if there is
				// one near, from after a space, a digit or ASCII punctuation (the widths of the text
				// before a word do not depend on the word). The text up to `prefix` is still in `ll`.
				int restart = std::max(0, prefix - 64);
				while ((restart > 0) && isTrail(ll->chars[restart]))
					restart--;
				for (int steps = 0; (steps < 256) && (restart > 0) &&
					(static_cast<unsigned char>(ll->chars[restart - 1]) >= 'A'); steps++) {
					restart--;
					while ((restart > 0) && isTrail(ll->chars[restart]))
						restart--;
				}

				// The new text (as the full layout below does it)
				const int lengthWithEOL = static_cast<int>(posLineEnd - posLineStart);
				model.pdoc->GetCharRange(ll->chars.get(), posLineStart, lengthWithEOL);
				model.pdoc->GetStyleRange(ll->styles.get(), posLineStart, lengthWithEOL);
				const int numCharsBeforeEOL = static_cast<int>(model.pdoc->LineEnd(line) - posLineStart);
				const unsigned char styleByteLast = (lengthWithEOL > 0) ? ll->styles[lengthWithEOL - 1] : 0;
				ll->chars[newLength] = 0;
				ll->styles[newLength] = styleByteLast;
				ll->xHighlightGuide = 0;
				ll->edgeColumn = -1;

				// ... to a little after the change, found the same way
				int resume = std::min(newLength, newLength - suffix + 64);
				while ((resume < newLength) && isTrail(ll->chars[resume]))
					resume++;
				for (int steps = 0; (steps < 256) && (resume < newLength) &&
					(static_cast<unsigned char>(ll->chars[resume - 1]) >= 'A'); steps++) {
					resume++;
					while ((resume < newLength) && isTrail(ll->chars[resume]))
						resume++;
				}

				// Move the positions of the unchanged end to where that text is now
				const int resumeOld = resume - (newLength - oldLength);
				const XYPOSITION xResumeOld = ll->positions[resumeOld];
				const XYPOSITION xEndOld = ll->positions[oldLength];
				if (resumeOld != resume) {
					memmove(&ll->positions[resume], &ll->positions[resumeOld],
						(static_cast<size_t>(newLength - resume) + 1) * sizeof(XYPOSITION));
				}

				// Sets positions[start + 1 .. end] from positions[start] (the loop of the full layout below)
				bool lastSegItalics = false;
				const auto layoutRange = [&](int start, int end) {
					BreakFinder bfLayout(ll, nullptr, Range(start, end), posLineStart, 0, false, model.pdoc, &model.reprs, nullptr);
					while (bfLayout.More()) {
						const TextSegment ts = bfLayout.Next();
						std::fill(&ll->positions[ts.start + 1], &ll->positions[ts.end() + 1], 0.0f);
						if (vstyle.styles[ll->styles[ts.start]].visible) {
							if (ts.representation) {
								XYPOSITION representationWidth = vstyle.controlCharWidth;
								if (ll->chars[ts.start] == '\t') {
									const XYPOSITION x = ll->positions[ts.start];
									representationWidth = NextTabstopPos(line, x, vstyle.tabWidth) - ll->positions[ts.start];
								} else {
									if (representationWidth <= 0.0) {
										XYPOSITION positionsRepr[256];
										posCache.MeasureWidths(surface, vstyle, STYLE_CONTROLCHAR, ts.representation->stringRep.c_str(),
											static_cast<unsigned int>(ts.representation->stringRep.length()), positionsRepr, model.pdoc);
										representationWidth = positionsRepr[ts.representation->stringRep.length() - 1] + vstyle.ctrlCharPadding;
									}
								}
								for (int ii = 0; ii < ts.length; ii++)
									ll->positions[ts.start + 1 + ii] = representationWidth;
							} else {
								if ((ts.length == 1) && (' ' == ll->chars[ts.start])) {
									ll->positions[ts.start + 1] = vstyle.styles[ll->styles[ts.start]].spaceWidth;
								} else {
									posCache.MeasureWidths(surface, vstyle, ll->styles[ts.start], &ll->chars[ts.start],
										ts.length, &ll->positions[ts.start + 1], model.pdoc);
								}
							}
							lastSegItalics = (!ts.representation) && ((ll->chars[ts.end() - 1] != ' ') && vstyle.styles[ll->styles[ts.start]].italic);
						}
						for (Sci::Position posToIncrease = ts.start + 1; posToIncrease <= ts.end(); posToIncrease++) {
							ll->positions[posToIncrease] += ll->positions[ts.start];
						}
					}
				};

				// The changed part. The platform may write one element more than it was asked for
				// (which is why `positions` has a spare one): keep the one after this part.
				const XYPOSITION afterResume = ll->positions[resume + 1];
				layoutRange(restart, resume);
				if (resume < newLength)
					ll->positions[resume + 1] = afterResume;

				// The unchanged end: the same widths, further left or right
				int tail = newLength;	// From where the rest has to be measured after all
				if (resume < newLength) {
					// Adding the shift must be exact (whole pixels, and not finer than a float holds at
					// the far end of the line): otherwise every edit would add an error.
					const auto exact = [xEndOld](XYPOSITION by) noexcept {
						const XYPOSITION largest = std::max(std::fabs(xEndOld), std::fabs(xEndOld + by));
						const XYPOSITION step = std::nextafter(largest, largest * 2.0f + 1.0f) - largest;
						return (by == std::floor(by)) && (step > 0) && (std::fmod(by, step) == 0);
					};
					XYPOSITION shift = ll->positions[resume] - xResumeOld;
					int done = resume;	// positions[done] is right, the ones after it are still the old ones
					while ((shift != 0) && (done < newLength)) {
						if (!exact(shift)) {
							tail = done;
							break;
						}
						const void *tab = memchr(&ll->chars[done], '\t', static_cast<size_t>(newLength - done));
						const int stop = tab ? static_cast<int>(static_cast<const char *>(tab) - ll->chars.get()) : newLength;
						for (int i = done + 1; i <= stop; i++)
							ll->positions[i] += shift;
						done = stop;
						if (tab) {
							// A tab is as wide as it takes to reach the next tab stop from where it starts,
							// so it takes up the shift (or turns it into a whole tab width).
							const XYPOSITION endOld = ll->positions[stop + 1];
							XYPOSITION endNew = ll->positions[stop];
							if (vstyle.styles[ll->styles[stop]].visible) {
								const XYPOSITION x = ll->positions[stop];
								endNew = (NextTabstopPos(line, x, vstyle.tabWidth) - x) + x;
							}
							ll->positions[stop + 1] = endNew;
							shift = endNew - endOld;
							done = stop + 1;
						}
					}
				}
				if (tail < newLength) {
					lastSegItalics = false;
					layoutRange(tail, newLength);
				}
				if (((tail < newLength) || (resume >= newLength)) && lastSegItalics) {
					// The end of the line was measured again (see the small hack in the full layout)
					ll->positions[newLength] += vstyle.lastSegItalicsOffset;
				}

				ll->numCharsInLine = newLength;
				ll->numCharsBeforeEOL = numCharsBeforeEOL;
				ll->widthLine = LineLayout::wrapWidthInfinite;
				ll->lines = 1;
				ll->validity = LineLayout::ValidLevel::positions;
				layoutReused = true;
			}
		}
		if (layoutReused) {
			// The layout is up to date except for the wrapping, which is done below
		} else
